//! quota.py 的 Rust 对应物：Agent 额度感知（事实模型 + 持久化 + 采集）。
//!
//! 设计原则：额度是**显示数据**——永不进入消息、索引、交接文档或任何
//! 上下文；诚实规则：无快照 = 无信息；数字一律是剩余量（油表）；
//! 重置时间已过的窗口作废。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

const STATE_FILE: &str = "quota-state.json";
// Claude 5 小时窗；weekly 由事件自带 kind 区分
const CLAUDE_WINDOW_KINDS: &[(&str, &str)] = &[
    ("five_hour", "five_hour"),
    ("seven_day", "weekly"),
    ("seven_day_opus", "weekly_opus"),
    ("seven_day_sonnet", "weekly_sonnet"),
];

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join(STATE_FILE)
}

fn load(data_dir: &Path) -> Value {
    std::fs::read_to_string(state_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|data| data.is_object())
        .unwrap_or_else(|| json!({}))
}

fn save(data_dir: &Path, state: &Value) {
    if let Some(parent) = state_path(data_dir).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(state_path(data_dir), state.to_string());
}

fn window_alive(resets_at: Option<f64>, now: f64) -> bool {
    match resets_at {
        Some(resets_at) => resets_at > now,
        None => true,
    }
}

/// 被动捕获 claude-code 的 rate_limit_event（一轮对话零额外调用）。
pub fn note_rate_limit_event(data_dir: &Path, source: &str, event: &Value) {
    if source != "claude-code" {
        return;
    }
    let raw = match event.get("raw").filter(|raw| raw.is_object()) {
        Some(raw) => raw,
        None => event,
    };
    let now = unix_now();
    let mut state = load(data_dir);
    let state_object = state.as_object_mut().expect("state is object");
    let entry = state_object
        .entry(source.to_string())
        .or_insert_with(|| json!({"windows": {}, "limited": false, "resets_at": null}));
    let entry_object = entry.as_object_mut().expect("entry is object");
    let windows = entry_object
        .entry("windows".to_string())
        .or_insert_with(|| json!({}));
    let unified = match raw.get("unifiedWindows").filter(|value| value.is_object()) {
        Some(unified) => unified.as_object().cloned().unwrap_or_default(),
        None => {
            let mut single = serde_json::Map::new();
            single.insert("five_hour".to_string(), raw.clone());
            single
        }
    };
    for (kind, window) in &unified {
        let mapped = CLAUDE_WINDOW_KINDS
            .iter()
            .find(|(raw_kind, _)| raw_kind == kind)
            .map(|(_, mapped)| mapped);
        let Some(mapped) = mapped else { continue };
        if !window.is_object() {
            continue;
        }
        let Some(utilization) = window.get("utilization").and_then(Value::as_f64) else {
            continue;
        };
        let resets = window.get("resets_at").and_then(Value::as_f64);
        let used_pct = ((utilization * 100.0).round() as i64).clamp(0, 100);
        if let Some(windows_object) = windows.as_object_mut() {
            windows_object.insert(
                mapped.to_string(),
                json!({
                    "used_pct": used_pct,
                    "resets_at": resets.map(Value::from).unwrap_or(Value::Null),
                }),
            );
        }
    }
    // primary 窗口（five_hour）驱动 limited 事实
    let primary = windows
        .get("five_hour")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(used) = primary.get("used_pct").and_then(Value::as_i64) {
        entry_object.insert("limited".to_string(), Value::from(used >= 100));
        entry_object.insert(
            "resets_at".to_string(),
            primary.get("resets_at").cloned().unwrap_or(Value::Null),
        );
    }
    entry_object.insert("observed_at".to_string(), json!(now));
    save(data_dir, &state);
}

/// 读出显示快照：过期窗口作废、过期 limited 失效、无数据 = 未知。
pub fn snapshot(data_dir: &Path, now: Option<f64>) -> Value {
    let now = now.unwrap_or_else(unix_now);
    let state = load(data_dir);
    let mut out = serde_json::Map::new();
    let Some(state_object) = state.as_object() else {
        return Value::Object(out);
    };
    for (source, entry) in state_object {
        let mut windows = serde_json::Map::new();
        for (kind, window) in entry
            .get("windows")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
        {
            let resets_at = window.get("resets_at").and_then(Value::as_f64);
            if !window_alive(resets_at, now) {
                continue;
            }
            windows.insert(kind, window);
        }
        let mut limited = entry.get("limited").and_then(Value::as_bool).unwrap_or(false);
        let resets_at = entry.get("resets_at").and_then(Value::as_f64);
        if limited && !window_alive(resets_at, now) {
            limited = false; // 重置时间已过：limited 失效（诚实规则）
        }
        if windows.is_empty() && !limited {
            continue; // 全部过期：这条 agent 就是"无信息"
        }
        let observed_at = entry.get("observed_at").cloned().unwrap_or(Value::Null);
        let age_seconds = observed_at.as_f64().map(|observed| ((now - observed) * 10.0).round() / 10.0);
        out.insert(
            source.clone(),
            json!({
                "limited": limited,
                "resets_at": entry.get("resets_at").cloned().unwrap_or(Value::Null),
                "windows": windows,
                "observed_at": observed_at,
                "age_seconds": age_seconds,
            }),
        );
    }
    Value::Object(out)
}

/// 从候选里选第一个未受限的（KNOWN 重置时间才算受限）；全受限返回 None。
pub fn prefer_not_limited(sources: &[&str], data_dir: &Path) -> Option<String> {
    let snap = snapshot(data_dir, None);
    let snap_object = snap.as_object()?;
    for source in sources {
        let limited = snap_object
            .get(*source)
            .and_then(|info| info.get("limited"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !limited {
            return Some(source.to_string());
        }
    }
    None
}

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

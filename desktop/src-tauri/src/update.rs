//! 更新检查：查询最新版本并与当前版本比较（update.py 的桌面版对应物）。
//!
//! 与 Python 版的差异：桌面版经 deb/GitHub Releases 分发，不走 PyPI——
//! 默认查询本仓库 GitHub Releases 的最新 tag（去 `v` 前缀），可用
//! `SESSION_TRAIL_UPDATE_URL` 覆盖为任意返回 `{"tag_name"| "version": "..."}`
//! 的 JSON 端点。
//!
//! 隐私与安全边界（与 update.py 一致）：
//! - 版本检查只取版本号元数据，不携带任何用户数据，结果缓存一天
//! - `SESSION_TRAIL_NO_UPDATE_CHECK` 可关闭 serve/GUI 启动时的后台刷新；
//!   显式动作（`version` / `update --check` / POST /api/update/check）不受
//!   缓存与环境开关约束，始终真查网络
//! - 不做静默自动更新：桌面版（deb）无自升级通道，`update` 只报告手动升级方式

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// 列表端点：桌面版发布用 `desktop-vX.Y.Z` tag（Python 版用裸 `vX.Y.Z`），
/// `releases/latest` 无法按前缀过滤，故取前 30 条挑最新的桌面 tag。
pub const RELEASES_URL: &str = "https://api.github.com/repos/fwt11/session-trail/releases?per_page=30";
pub const DESKTOP_TAG_PREFIX: &str = "desktop-v";
pub const CHECK_INTERVAL_SECONDS: f64 = 86400.0;
pub const FETCH_TIMEOUT_SECS: u64 = 10;

pub fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// `_version_tuple`：0.6.0 → [0,6,0]；容忍 0.6.0rc1 等后缀（数字段取整，同 Python）。
fn version_tuple(value: &str) -> Vec<u64> {
    let mut parts: Vec<u64> = Vec::new();
    for chunk in value.trim().split('.') {
        let digits: String = chunk.chars().take_while(|c| c.is_ascii_digit()).collect();
        parts.push(digits.parse().unwrap_or(0));
    }
    if parts.is_empty() {
        parts.push(0);
    }
    parts
}

/// has_update：latest 严格大于 current 才提示（相等/缺失均不算）。
pub fn has_update(current: &str, latest: Option<&str>) -> bool {
    match latest {
        Some(latest) if !latest.is_empty() => version_tuple(latest) > version_tuple(current),
        _ => false,
    }
}

fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join("update-check.json")
}

fn now_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

/// 缓存结构：{"latest": str|null, "checked_at": epoch 秒, "error": str|null}
pub fn read_cache(data_dir: &Path) -> Option<serde_json::Map<String, Value>> {
    let raw = std::fs::read_to_string(cache_path(data_dir)).ok()?;
    let data: Value = serde_json::from_str(&raw).ok()?;
    data.as_object().cloned()
}

pub fn write_cache(data_dir: &Path, latest: Option<&str>, error: Option<&str>) {
    let cache = serde_json::json!({
        "latest": latest,
        "checked_at": now_epoch(),
        "error": error,
    });
    if let Some(parent) = cache_path(data_dir).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(cache_path(data_dir), cache.to_string());
}

/// 缓存年龄（秒）；无缓存返回 None。
pub fn cache_age(data_dir: &Path) -> Option<f64> {
    let cached = read_cache(data_dir)?;
    let checked_at = cached.get("checked_at").and_then(Value::as_f64).unwrap_or(0.0);
    Some((now_epoch() - checked_at).max(0.0))
}

/// 从 release JSON 中解析最新桌面版版本号；None = 端点正常但无桌面发布。
/// - 数组（GitHub releases 列表）：取第一个带 `desktop-v` 前缀的 tag
/// - 单对象（GitHub latest / SESSION_TRAIL_UPDATE_URL 自定义端点）：
///   `tag_name`/`version` 字段，容忍 `desktop-v` 或裸 `v` 前缀
fn parse_latest(data: &Value) -> Option<String> {
    let tag = match data {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.get("tag_name").and_then(Value::as_str))
            .find_map(|tag| {
                tag.trim()
                    .strip_prefix(DESKTOP_TAG_PREFIX)
                    .map(str::to_string)
            })?,
        _ => {
            let tag = data
                .get("tag_name")
                .or_else(|| data.get("version"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let stripped = tag
                .strip_prefix(DESKTOP_TAG_PREFIX)
                .or_else(|| tag.strip_prefix('v'))
                .unwrap_or(tag);
            if stripped.is_empty() {
                return None;
            }
            stripped.to_string()
        }
    };
    if tag.is_empty() { None } else { Some(tag) }
}

/// 从远端拉取最新版本号（阻塞，含超时；调用方负责放入阻塞线程）。
fn fetch_latest() -> Result<Option<String>, String> {
    let url = std::env::var("SESSION_TRAIL_UPDATE_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| RELEASES_URL.to_string());
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(FETCH_TIMEOUT_SECS))
        .build();
    let response = agent
        .get(&url)
        .set("User-Agent", "session-trail-desktop")
        .call()
        .map_err(|error| error.to_string())?;
    let data: Value = response.into_json().map_err(|error| error.to_string())?;
    Ok(parse_latest(&data))
}

/// 查询最新版本；缓存一天（force 绕过）。网络失败时保留陈旧缓存并记录错误。
pub fn latest_version(data_dir: &Path, force: bool) -> Option<String> {
    let cached = read_cache(data_dir);
    if !force {
        if let Some(cached) = &cached {
            let checked_at = cached.get("checked_at").and_then(Value::as_f64).unwrap_or(0.0);
            if now_epoch() - checked_at < CHECK_INTERVAL_SECONDS {
                return cached
                    .get("latest")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
        }
    }
    match fetch_latest() {
        Ok(Some(latest)) => {
            write_cache(data_dir, Some(&latest), None);
            Some(latest)
        }
        Ok(None) => {
            // 端点正常但尚无桌面发布：记录「已检查、无版本」，清掉过期旧值
            write_cache(data_dir, None, None);
            None
        }
        Err(error) => {
            // 网络失败：保留陈旧缓存并记录错误，供诊断（状态端点可见）。
            let stale = cached
                .as_ref()
                .and_then(|cache| cache.get("latest"))
                .and_then(Value::as_str)
                .map(str::to_string);
            write_cache(data_dir, stale.as_deref(), Some(&error));
            stale
        }
    }
}

/// serve/GUI 启动时后台强制刷新一次更新缓存（绕过 24h 缓存，失败静默）；
/// `SESSION_TRAIL_NO_UPDATE_CHECK` 可整体关闭（对齐 cli.py serve 的启动刷新）。
pub fn refresh_update_cache_background(data_dir: PathBuf) {
    if crate::runtime::env_flag("SESSION_TRAIL_NO_UPDATE_CHECK") {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("update-check".to_string())
        .spawn(move || {
            let _ = latest_version(&data_dir, true);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_tuple_tolerates_suffixes() {
        assert_eq!(version_tuple("0.6.0"), vec![0, 6, 0]);
        assert_eq!(version_tuple("0.6.0rc1"), vec![0, 6, 0]);
        assert_eq!(version_tuple(""), vec![0]);
        // 同 Python _version_tuple：字母开头的段取 0（`v1.2` → (0, 2)；
        // `v` 前缀在 fetch_latest 已剥离，此处仅验证容错行为）
        assert_eq!(version_tuple("v1.2"), vec![0, 2]);
    }

    #[test]
    fn parse_latest_picks_desktop_tag_from_list() {
        // GitHub releases 列表：Python 版（裸 v）在前，桌面版在后——仍取 desktop- 前缀
        let data: Value = serde_json::from_str(
            r#"[{"tag_name":"v0.9.12"},{"tag_name":"desktop-v0.1.0"},{"tag_name":"desktop-v0.0.9"}]"#,
        )
        .unwrap();
        assert_eq!(parse_latest(&data).as_deref(), Some("0.1.0"));
        // 列表里没有桌面发布 → None
        let data: Value = serde_json::from_str(r#"[{"tag_name":"v0.9.12"}]"#).unwrap();
        assert_eq!(parse_latest(&data), None);
    }

    #[test]
    fn parse_latest_single_object_tolerates_prefixes() {
        // GitHub latest / 自定义端点的单对象形态
        let data: Value = serde_json::from_str(r#"{"tag_name":"desktop-v0.2.0"}"#).unwrap();
        assert_eq!(parse_latest(&data).as_deref(), Some("0.2.0"));
        let data: Value = serde_json::from_str(r#"{"tag_name":"v0.2.0"}"#).unwrap();
        assert_eq!(parse_latest(&data).as_deref(), Some("0.2.0"));
        let data: Value = serde_json::from_str(r#"{"version":"0.3.0"}"#).unwrap();
        assert_eq!(parse_latest(&data).as_deref(), Some("0.3.0"));
        assert_eq!(parse_latest(&Value::Null), None);
    }

    #[test]
    fn has_update_numeric_not_lexicographic() {
        assert!(has_update("0.9.9", Some("0.10.1")));
        assert!(!has_update("0.10.1", Some("0.9.9")));
        assert!(!has_update("0.10.1", Some("0.10.1")));
        assert!(!has_update("0.10.1", None));
        assert!(!has_update("0.10.1", Some("")));
    }

    #[test]
    fn cache_roundtrip_and_age() {
        let data = tempfile::tempdir().unwrap();
        let dir = data.path();
        assert!(read_cache(dir).is_none());
        assert!(cache_age(dir).is_none());
        write_cache(dir, Some("9.9.9"), None);
        let cache = read_cache(dir).unwrap();
        assert_eq!(cache.get("latest").and_then(Value::as_str), Some("9.9.9"));
        assert!(cache.get("error").map(Value::is_null).unwrap_or(false));
        let age = cache_age(dir).unwrap();
        assert!((0.0..1.0).contains(&age));
        // 错误也入缓存（诊断可见）
        write_cache(dir, None, Some("Timeout"));
        let cache = read_cache(dir).unwrap();
        assert_eq!(cache.get("error").and_then(Value::as_str), Some("Timeout"));
    }

    #[test]
    fn fresh_cache_answers_without_network() {
        let data = tempfile::tempdir().unwrap();
        let dir = data.path();
        write_cache(dir, Some("99.0.0"), None);
        // force=false 且缓存新鲜：不触网直接返回缓存值
        assert_eq!(latest_version(dir, false).as_deref(), Some("99.0.0"));
    }

    #[test]
    fn stale_cache_survives_fetch_failure() {
        let data = tempfile::tempdir().unwrap();
        let dir = data.path();
        write_cache(dir, Some("1.2.3"), None);
        // 把 checked_at 拨回两天前，使缓存过期
        let mut cache = read_cache(dir).unwrap();
        cache.insert(
            "checked_at".to_string(),
            Value::from(now_epoch() - 2.0 * CHECK_INTERVAL_SECONDS),
        );
        std::fs::write(cache_path(dir), Value::Object(cache).to_string()).unwrap();
        // 指向必然拒绝连接的回环地址，确定性离线
        std::env::set_var("SESSION_TRAIL_UPDATE_URL", "http://127.0.0.1:1/x");
        let latest = latest_version(dir, true);
        std::env::remove_var("SESSION_TRAIL_UPDATE_URL");
        // 陈旧缓存幸存且错误入缓存
        assert_eq!(latest.as_deref(), Some("1.2.3"));
        let cache = read_cache(dir).unwrap();
        assert_eq!(cache.get("latest").and_then(Value::as_str), Some("1.2.3"));
        assert!(cache.get("error").map(|e| !e.is_null()).unwrap_or(false));
    }
}

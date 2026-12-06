//! 应用设置（阶段 2）：`<data_dir>/settings.json`，经 /api/settings GET/PUT 读写。
//! 主题/语言属纯展示偏好，存前端 localStorage；这里只放需要后端生效的项。
//! 白名单写入：未知键丢弃、数值钳制，防止手滑写坏扫描循环。

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// 扫描安全网轮询间隔的合法范围（秒）
pub const SCAN_INTERVAL_MIN: u64 = 60;
pub const SCAN_INTERVAL_MAX: u64 = 3600;
pub const SCAN_INTERVAL_DEFAULT: u64 = 300;

pub fn settings_path(data_dir: Option<&Path>) -> PathBuf {
    let base = data_dir
        .map(|path| path.to_path_buf())
        .or_else(|| dirs::home_dir().map(|home| home.join(".session-trail")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("settings.json")
}

/// 读取设置；文件缺失/损坏时返回默认值（诚实降级，不报错打扰）
pub fn load(data_dir: Option<&Path>) -> Value {
    let default = json!({ "scan_interval_secs": SCAN_INTERVAL_DEFAULT });
    let Some(bytes) = std::fs::read(settings_path(data_dir)).ok() else {
        return default;
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return default;
    };
    // 归一化：缺键补默认、越界钳制
    if value.get("scan_interval_secs").and_then(Value::as_u64).is_none() {
        value["scan_interval_secs"] = json!(SCAN_INTERVAL_DEFAULT);
    }
    let interval = value["scan_interval_secs"].as_u64().unwrap_or(SCAN_INTERVAL_DEFAULT);
    value["scan_interval_secs"] = json!(interval.clamp(SCAN_INTERVAL_MIN, SCAN_INTERVAL_MAX));
    value
}

/// 白名单保存：只接受已知键
pub fn save(data_dir: Option<&Path>, payload: &Value) -> Result<Value, String> {
    let mut current = load(data_dir);
    if let Some(v) = payload.get("scan_interval_secs").and_then(Value::as_u64) {
        current["scan_interval_secs"] = json!(v.clamp(SCAN_INTERVAL_MIN, SCAN_INTERVAL_MAX));
    }
    let path = settings_path(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let pretty = serde_json::to_string_pretty(&current).map_err(|error| error.to_string())?;
    std::fs::write(&path, pretty).map_err(|error| error.to_string())?;
    Ok(current)
}

/// 扫描间隔（秒）：设置值，缺省 300
pub fn scan_interval_secs(data_dir: Option<&Path>) -> u64 {
    load(data_dir)
        .get("scan_interval_secs")
        .and_then(Value::as_u64)
        .unwrap_or(SCAN_INTERVAL_DEFAULT)
}

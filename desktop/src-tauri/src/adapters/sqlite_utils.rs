//! adapters/sqlite_utils.py 的 Rust 对应物：只读连接（URI mode=ro）。
//!
//! 对各家 agent 的 SQLite 库一律只读打开；busy_timeout 对齐 Python 版。

use rusqlite::Connection;

use crate::models::AdapterStatus;

pub fn open_readonly(path: &std::path::Path) -> Result<Connection, rusqlite::Error> {
    let uri = format!("file:{}?mode=ro", uri_encode(&path.to_string_lossy()));
    let connection = Connection::open_with_flags_and_vfs(
        uri,
        rusqlite::OpenFlags::SQLITE_OPEN_URI | rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        "unix",
    )?;
    let _ = connection.busy_timeout(std::time::Duration::from_millis(250));
    let _ = connection.pragma_update(None, "query_only", "ON");
    Ok(connection)
}

/// rusqlite 行值 → serde_json::Value（供 to_utc_iso 等复用）
pub fn sql_to_json(value: &rusqlite::types::Value) -> serde_json::Value {
    match value {
        rusqlite::types::Value::Null => serde_json::Value::Null,
        rusqlite::types::Value::Integer(number) => serde_json::Value::from(*number),
        rusqlite::types::Value::Real(number) => serde_json::Value::from(*number),
        rusqlite::types::Value::Text(text) => serde_json::Value::from(text.clone()),
        rusqlite::types::Value::Blob(blob) => {
            serde_json::Value::String(String::from_utf8_lossy(blob).into_owned())
        }
    }
}

/// 各适配器共用的 `_error_status`：locked/busy → error（临时），
/// 其他 → incompatible（schema 不兼容）。
pub fn sqlite_error_status(source: &str, error: &rusqlite::Error) -> AdapterStatus {
    let temporary = matches!(
        error,
        rusqlite::Error::SqliteFailure(ffi, _)
            if matches!(ffi.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    ) || {
        let text = error.to_string().to_lowercase();
        text.contains("locked") || text.contains("busy")
    };
    AdapterStatus {
        source: source.to_string(),
        kind: if temporary { "error" } else { "incompatible" }.to_string(),
        message: if temporary {
            "database temporarily unavailable".to_string()
        } else {
            "database schema incompatible".to_string()
        },
        record_count: 0,
        error_count: 0,
        last_scanned_at: None,
    }
}

/// 对 URI 路径段做百分号编码（file: URI 里不能裸写 ?/#/空格 等）。
fn uri_encode(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

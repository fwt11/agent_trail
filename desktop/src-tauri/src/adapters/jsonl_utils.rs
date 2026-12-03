//! adapters/jsonl_utils.py 的 Rust 对应物：JSONL 读取 + sha256 指纹 + 时间归一。

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub struct JsonlReadResult {
    pub records: Vec<Value>,
    pub error_count: usize,
}

/// jsonl_utils.read_jsonl_records：完整解析 JSONL（不裁剪字段）。
/// 非 dict 行、空行、解析失败行计入 error_count 并跳过。
pub fn read_jsonl_records(path: &Path) -> std::io::Result<JsonlReadResult> {
    let handle = File::open(path)?;
    let mut records = Vec::new();
    let mut error_count = 0usize;
    for line in BufReader::new(handle).split(b'\n') {
        let raw = match line {
            Ok(raw) => raw,
            Err(_) => {
                error_count += 1;
                continue;
            }
        };
        let trimmed: &[u8] = {
            let start = raw.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(raw.len());
            let end = raw
                .iter()
                .rposition(|b| !b.is_ascii_whitespace())
                .map_or(0, |position| position + 1);
            &raw[start..end]
        };
        if trimmed.is_empty() {
            continue;
        }
        let text = match std::str::from_utf8(trimmed) {
            Ok(text) => text,
            Err(_) => {
                error_count += 1;
                continue;
            }
        };
        match serde_json::from_str::<Value>(text) {
            Ok(value) if value.is_object() => records.push(value),
            _ => error_count += 1,
        }
    }
    Ok(JsonlReadResult {
        records,
        error_count,
    })
}

/// jsonl_utils.to_utc_iso：ISO 字符串 / 数值时间戳 → UTC ISO（微秒精度）。
/// 数值 ≥ 1e11 视为毫秒。解析失败返回 None（防御式，不中断整个文件）。
pub fn to_utc_iso(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => parse_iso_string(text).map(format_iso),
        Value::Number(number) => {
            if let Some(int_val) = number.as_i64() {
                if int_val.abs() >= 100_000_000_000 {
                    let secs = int_val.div_euclid(1000);
                    let nanos = (int_val.rem_euclid(1000) as u32) * 1_000_000;
                    return Utc.timestamp_opt(secs, nanos).single().map(format_iso);
                }
                return Utc.timestamp_opt(int_val, 0).single().map(format_iso);
            }
            let numeric = number.as_f64()?;
            if !numeric.is_finite() {
                return None;
            }
            let seconds = if numeric.abs() >= 100_000_000_000.0 {
                numeric / 1000.0
            } else {
                numeric
            };
            // 按微秒四舍五入（对齐 Python datetime.fromtimestamp 的 float→microsecond 精度）
            let total_micros = (seconds * 1_000_000.0).round() as i64;
            let whole_secs = total_micros.div_euclid(1_000_000);
            let nanos = (total_micros.rem_euclid(1_000_000) as u32) * 1000;
            Utc.timestamp_opt(whole_secs, nanos)
                .single()
                .map(format_iso)
        }
        _ => None,
    }
}

/// 对齐 Python `datetime.isoformat()`：微秒为 0 时省略小数部分，
/// 否则固定 6 位微秒。两版导出的时间字符串据此完全一致。
pub fn format_iso(stamp: DateTime<Utc>) -> String {
    let nanos = stamp.timestamp_subsec_nanos();
    let micros = (nanos + 500) / 1000;
    let rounded = if micros >= 1_000_000 {
        Utc.timestamp_opt(stamp.timestamp() + 1, 0)
            .single()
            .unwrap_or(stamp)
    } else {
        Utc.timestamp_opt(stamp.timestamp(), micros * 1000)
            .single()
            .unwrap_or(stamp)
    };
    if rounded.timestamp_subsec_nanos() == 0 {
        rounded.to_rfc3339_opts(SecondsFormat::Secs, false)
    } else {
        rounded.to_rfc3339_opts(SecondsFormat::Micros, false)
    }
}

fn parse_iso_string(text: &str) -> Option<DateTime<Utc>> {
    let normalized = text.trim();
    if let Ok(stamp) = DateTime::parse_from_rfc3339(normalized) {
        return Some(stamp.with_timezone(&Utc));
    }
    // Python fromisoformat 容忍空格分隔（"2026-01-01 00:00:00+00:00"）
    if let Ok(stamp) = DateTime::parse_from_rfc3339(&normalized.replace(' ', "T")) {
        return Some(stamp.with_timezone(&Utc));
    }
    // 无时区的 naive 时间按 UTC 处理（对齐 Python replace(tzinfo=utc)）
    let naive_formats = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"];
    for format in naive_formats {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(normalized, format) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    None
}

/// jsonl_utils.fingerprint_paths：sha256(adapter + 排序后 路径\0size\0mtime_ns)。
/// 缺失/不可 stat 的文件跳过（Python 里 stat 异常会让整个 scan 失败，
/// 这里防御式跳过——误触发退化为重扫一遍）。
pub fn fingerprint_paths(paths: &[PathBuf], adapter_version: i64) -> Option<String> {
    let mut sorted: Vec<&PathBuf> = paths.iter().collect();
    sorted.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    let mut digest = Sha256::new();
    digest.update(format!("adapter:{adapter_version}\n").as_bytes());
    for path in sorted {
        let metadata = match path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(_) => return None,
        };
        let mtime_ns = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        digest.update(
            format!(
                "{}\0{}\0{}\n",
                path.to_string_lossy(),
                metadata.len(),
                mtime_ns
            )
            .as_bytes(),
        );
    }
    Some(hex(&digest.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_jsonl(dir: &Path, name: &str, lines: &[&str]) -> PathBuf {
        let path = dir.join(name);
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        path
    }

    #[test]
    fn reads_objects_and_counts_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_jsonl(
            dir.path(),
            "a.jsonl",
            &[
                r#"{"type":"user","timestamp":"2026-01-01T00:00:00Z"}"#,
                "",
                "not json",
                r#"[1,2]"#,
                r#"{"type":"assistant"}"#,
            ],
        );
        let result = read_jsonl_records(&path).unwrap();
        assert_eq!(result.records.len(), 2);
        assert_eq!(result.error_count, 2); // 空行不计，坏行 + 非对象行
    }

    #[test]
    fn normalizes_timestamps() {
        // 对齐 Python isoformat：微秒为 0 时省略小数
        let iso = to_utc_iso(&serde_json::json!("2026-01-01T08:00:00+08:00")).unwrap();
        assert_eq!(iso, "2026-01-01T00:00:00+00:00");
        let iso_z = to_utc_iso(&serde_json::json!("2026-01-01T00:00:00Z")).unwrap();
        assert_eq!(iso_z, "2026-01-01T00:00:00+00:00");
        // 毫秒时间戳精确整数换算（避免 f64 精度丢失导致差 1 微秒）
        let ms = to_utc_iso(&serde_json::json!(1767225600000_i64)).unwrap();
        assert_eq!(ms, "2026-01-01T00:00:00+00:00");
        let ms_frac = to_utc_iso(&serde_json::json!(1757245718534_i64)).unwrap();
        assert_eq!(ms_frac, "2025-09-07T11:48:38.534000+00:00");
        // 浮点亚微秒四舍五入到最近微秒
        let precise = to_utc_iso(&serde_json::json!(1767225600.1234565)).unwrap();
        assert_eq!(precise, "2026-01-01T00:00:00.123457+00:00");
        assert!(to_utc_iso(&serde_json::json!("garbage")).is_none());
    }

    #[test]
    fn fingerprint_stable_and_sensitive() {
        let dir = tempfile::tempdir().unwrap();
        let a = write_jsonl(dir.path(), "a.jsonl", &[r#"{"x":1}"#]);
        let b = write_jsonl(dir.path(), "b.jsonl", &[r#"{"x":2}"#]);
        let paths = vec![a.clone(), b.clone()];
        let first = fingerprint_paths(&paths, 1).unwrap();
        let second = fingerprint_paths(&paths, 1).unwrap();
        assert_eq!(first, second);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let mut file = std::fs::OpenOptions::new().append(true).open(&a).unwrap();
        writeln!(file, r#"{{"x":3}}"#).unwrap();
        drop(file);
        let third = fingerprint_paths(&paths, 1).unwrap();
        assert_ne!(first, third);
        let other_version = fingerprint_paths(&paths, 2).unwrap();
        assert_ne!(first, other_version);
    }
}

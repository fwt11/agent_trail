//! adapters/pi.py 的 Rust 对应物（逐条对齐解析语义）。

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{format_iso, fingerprint_paths, read_jsonl_records, to_utc_iso};
use super::{Adapter, ScanResult};

/// _message_text：字符串或块数组（text 块；thinking 等跳过）。
fn message_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            let mut parts: Vec<&str> = Vec::new();
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            parts.push(text);
                        }
                    }
                }
            }
            parts.join("\n")
        }
        _ => String::new(),
    }
}

fn collect_jsonl(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_jsonl(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
}

pub struct PiAdapter {
    home: PathBuf,
}

impl PiAdapter {
    pub fn new(home: &Path) -> Self {
        PiAdapter {
            home: home.to_path_buf(),
        }
    }

    fn root(&self) -> PathBuf {
        self.home.join(".pi/agent/sessions")
    }
}

impl Adapter for PiAdapter {
    fn source(&self) -> &'static str {
        "pi"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![(self.root(), true)]
    }

    fn discover(&self) -> AdapterStatus {
        AdapterStatus {
            source: self.source().to_string(),
            kind: if self.root().is_dir() {
                "ok"
            } else {
                "unavailable"
            }
            .to_string(),
            message: String::new(),
            record_count: 0,
            error_count: 0,
            last_scanned_at: None,
        }
    }

    fn scan(&self, previous_fingerprint: Option<&str>, now: &str) -> Result<ScanResult, String> {
        let discovery = self.discover();
        if discovery.kind == "unavailable" {
            return Ok(ScanResult {
                status: discovery,
                fingerprint: None,
                sessions: Vec::new(),
                changed: true,
            });
        }
        let mut paths: Vec<PathBuf> = Vec::new();
        collect_jsonl(&self.root(), &mut paths);
        let fingerprint = fingerprint_paths(&paths, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(
                AdapterStatus {
                    source: self.source().to_string(),
                    kind: "ok".to_string(),
                    message: String::new(),
                    record_count: paths.len() as u64,
                    error_count: 0,
                    last_scanned_at: None,
                },
                Some(fingerprint),
            ));
        }
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut error_count = 0usize;
        for path in &paths {
            let Ok(parsed) = read_jsonl_records(path) else {
                error_count += 1;
                continue;
            };
            error_count += parsed.error_count;
            let header = parsed.records.iter().find(|record| {
                record.get("type").and_then(Value::as_str) == Some("session")
                    && record.get("id").is_some()
            });
            let Some(header) = header else {
                error_count += 1;
                continue;
            };
            let Some(cwd) = header.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty())
            else {
                error_count += 1;
                continue;
            };
            let mut timestamps: Vec<String> = Vec::new();
            for record in &parsed.records {
                if let Some(stamp) = record.get("timestamp").filter(|stamp| !stamp.is_null()) {
                    match to_utc_iso(stamp) {
                        Some(normalized) => timestamps.push(normalized),
                        None => error_count += 1,
                    }
                }
            }
            // 标题：倒序找 session_name/session_title/name/title 记录
            let title = parsed
                .records
                .iter()
                .rev()
                .find(|record| {
                    matches!(
                        record.get("type").and_then(Value::as_str),
                        Some("session_name") | Some("session_title") | Some("name") | Some("title")
                    ) && (record.get("name").and_then(Value::as_str).is_some_and(|v| !v.is_empty())
                        || record
                            .get("title")
                            .and_then(Value::as_str)
                            .is_some_and(|v| !v.is_empty()))
                })
                .and_then(|record| {
                    record
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .or_else(|| record.get("title").and_then(Value::as_str))
                        .map(String::from)
                });
            let updated_at = if timestamps.is_empty() {
                let mtime = path
                    .symlink_metadata()
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .map(chrono::DateTime::<chrono::Utc>::from);
                match mtime {
                    Some(time) => format_iso(time),
                    None => {
                        error_count += 1;
                        continue;
                    }
                }
            } else {
                timestamps.iter().max().cloned().unwrap()
            };
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id: match header.get("id") {
                    Some(Value::String(text)) => text.clone(),
                    Some(other) => other.to_string(),
                    None => String::new(),
                },
                workdir: cwd.to_string(),
                title: title.clone(),
                title_source: if title.is_some() { "native" } else { "fallback" }.to_string(),
                created_at: timestamps.iter().min().cloned(),
                updated_at,
                additions: None,
                deletions: None,
                files_changed: None,
                source_locator: path.to_string_lossy().into_owned(),
                resume_kind: "none".to_string(),
                resume_ref: None,
                archived: false,
                adapter_version: self.adapter_version(),
                source_fingerprint: fingerprint.clone(),
                last_scanned_at: now.to_string(),
                workdir_normalized: String::new(),
                source_missing: false,
            });
        }
        Ok(ScanResult {
            status: AdapterStatus {
                source: self.source().to_string(),
                kind: "ok".to_string(),
                message: String::new(),
                record_count: sessions.len() as u64,
                error_count: error_count as u64,
                last_scanned_at: None,
            },
            fingerprint: Some(fingerprint),
            sessions,
            changed: true,
        })
    }

    /// type=="message" 记录内嵌 message={role, content}。
    fn read_messages(&self, session: &ActivitySession) -> Option<ConversationContent> {
        if session.source_locator.is_empty() {
            return None;
        }
        let path = PathBuf::from(&session.source_locator);
        if !path.is_file() {
            return None;
        }
        let parsed = read_jsonl_records(&path).ok()?;
        let mut messages: Vec<ConversationMessage> = Vec::new();
        for record in &parsed.records {
            if record.get("type").and_then(Value::as_str) != Some("message") {
                continue;
            }
            let message = record.get("message").and_then(Value::as_object);
            let Some(message) = message else { continue };
            let role = message.get("role").and_then(Value::as_str);
            let Some(role @ ("user" | "assistant")) = role else {
                continue;
            };
            let text = message_text(message.get("content"));
            if text.is_empty() {
                continue;
            }
            let timestamp = match record.get("timestamp") {
                Some(value) if value.is_string() => to_utc_iso(value),
                _ => None,
            };
            messages.push(ConversationMessage {
                role: role.to_string(),
                text,
                timestamp,
                kind: "text".to_string(),
            });
        }
        Some(ConversationContent {
            messages,
            truncated: false,
        })
    }

    fn resume_plan(&self, session: &ActivitySession) -> ResumePlan {
        ResumePlan {
            kind: "none".to_string(),
            workdir: session.workdir.clone(),
            executable: None,
            args: Vec::new(),
            reason: "Pi session restoration was not verified".to_string(),
        }
    }

    fn supports_content(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    #[test]
    fn scans_session_headers_and_reads_messages() {
        let home = tempfile::tempdir().unwrap();
        let adapter = PiAdapter::new(home.path());
        let session_file = home
            .path()
            .join(".pi/agent/sessions/2026/01/p1.jsonl");
        fs::create_dir_all(session_file.parent().unwrap()).unwrap();
        let mut file = fs::File::create(&session_file).unwrap();
        for line in [
            serde_json::json!({"type":"session","id":"p1","cwd":"/home/u/pi-proj","timestamp":"2026-01-01T00:00:00Z"}),
            serde_json::json!({"type":"session_name","name":"pi 命名","timestamp":"2026-01-01T00:01:00Z"}),
            serde_json::json!({"type":"message","timestamp":"2026-01-01T00:02:00Z","message":{"role":"user","content":"你好 pi"}}),
            serde_json::json!({"type":"message","timestamp":"2026-01-01T00:03:00Z","message":{"role":"assistant","content":[{"type":"text","text":"你好！"},{"type":"thinking","text":"忽略"}]}}),
        ] {
            writeln!(file, "{line}").unwrap();
        }
        drop(file);

        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "p1");
        assert_eq!(session.workdir, "/home/u/pi-proj");
        assert_eq!(session.title.as_deref(), Some("pi 命名"));
        assert_eq!(session.created_at.as_deref(), Some("2026-01-01T00:00:00+00:00"));

        let content = adapter.read_messages(session).unwrap();
        assert_eq!(content.messages.len(), 2);
        assert_eq!(content.messages[0].text, "你好 pi");
        assert_eq!(content.messages[1].text, "你好！"); // thinking 块跳过
    }
}

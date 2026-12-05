//! adapters/kimi_code.py 的 Rust 对应物（逐条对齐解析语义）。

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{fingerprint_paths, read_jsonl_records, to_utc_iso};
use super::{Adapter, ScanResult};

/// _content_text：content 数组里 type=="text" 且非空的块，按 \n 拼接。
fn content_text(content: Option<&Value>) -> String {
    let blocks = match content.and_then(Value::as_array) {
        Some(blocks) => blocks,
        None => return String::new(),
    };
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

pub struct KimiCodeAdapter {
    home: PathBuf,
}

impl KimiCodeAdapter {
    pub fn new(home: &Path) -> Self {
        KimiCodeAdapter {
            home: home.to_path_buf(),
        }
    }

    fn root(&self) -> PathBuf {
        self.home.join(".kimi-code")
    }

    fn index_path(&self) -> PathBuf {
        self.root().join("session_index.jsonl")
    }

    /// _state_path：sessionDir 相对路径以 root 为基
    fn state_path(&self, entry: &Value) -> PathBuf {
        let session_dir = entry
            .get("sessionDir")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut session_dir = PathBuf::from(session_dir);
        if !session_dir.is_absolute() {
            session_dir = self.root().join(session_dir);
        }
        session_dir.join("state.json")
    }

    fn wire_path(&self, session: &ActivitySession) -> Option<PathBuf> {
        let locator = PathBuf::from(&session.source_locator);
        if locator.file_name().is_none() {
            return None;
        }
        let wire = locator
            .parent()?
            .join("agents")
            .join("main")
            .join("wire.jsonl");
        if wire.is_file() {
            Some(wire)
        } else {
            None
        }
    }
}

impl Adapter for KimiCodeAdapter {
    fn source(&self) -> &'static str {
        "kimi-code"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![(self.root(), true)]
    }

    fn discover(&self) -> AdapterStatus {
        AdapterStatus {
            source: self.source().to_string(),
            kind: if self.index_path().is_file() {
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
        let index = read_jsonl_records(&self.index_path())
            .map_err(|error| format!("read index: {error}"))?;
        let entries: Vec<&Value> = index
            .records
            .iter()
            .filter(|item| item.get("sessionId").is_some())
            .collect();
        let state_paths: Vec<PathBuf> = entries.iter().map(|item| self.state_path(item)).collect();
        let mut fingerprint_inputs = vec![self.index_path()];
        fingerprint_inputs.extend(state_paths.iter().cloned());
        // 任一 state.json 不可 stat → 对齐 Python 版让 scan 抛异常 → kind=error
        let fingerprint = fingerprint_paths(&fingerprint_inputs, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(
                AdapterStatus {
                    source: self.source().to_string(),
                    kind: "ok".to_string(),
                    message: String::new(),
                    record_count: entries.len() as u64,
                    error_count: index.error_count as u64,
                    last_scanned_at: None,
                },
                Some(fingerprint),
            ));
        }
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut error_count = index.error_count;
        for entry in entries {
            let state_path = self.state_path(entry);
            let parsed = std::fs::read_to_string(&state_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
            let Some(raw) = parsed else {
                error_count += 1;
                continue;
            };
            let state_field = |key: &str| raw.get(key).cloned();
            let Some(session_id) = entry
                .get("sessionId")
                .and_then(Value::as_str)
                .map(String::from)
            else {
                error_count += 1;
                continue;
            };
            let workdir = state_field("cwd")
                .or_else(|| entry.get("workDir").cloned())
                .and_then(|value| match value {
                    Value::String(text) if !text.is_empty() => Some(text),
                    _ => None,
                })
                .unwrap_or_default();
            if workdir.is_empty() {
                error_count += 1;
                continue;
            }
            let title = state_field("title").and_then(|value| match value {
                Value::String(text) if !text.is_empty() => Some(text),
                Value::String(_) => None,
                other if !other.is_null() => Some(other.to_string()),
                _ => None,
            });
            let updated = state_field("updatedAt")
                .filter(|value| !value.is_null())
                .unwrap_or_else(|| {
                    let mtime = state_path
                        .symlink_metadata()
                        .ok()
                        .and_then(|metadata| metadata.modified().ok())
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_secs_f64())
                        .unwrap_or(0.0);
                    serde_json::json!(mtime)
                });
            let created = state_field("createdAt").filter(|value| !value.is_null());
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id,
                workdir,
                title: title.clone(),
                title_source: if title.is_some() { "native" } else { "fallback" }.to_string(),
                created_at: created.as_ref().and_then(to_utc_iso),
                updated_at: to_utc_iso(&updated)
                    .ok_or_else(|| "bad updatedAt".to_string())?,
                source_locator: state_path.to_string_lossy().into_owned(),
                resume_kind: "cli".to_string(),
                resume_ref: Some(
                    entry
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                ),
                archived: state_field("archived")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false),
                adapter_version: self.adapter_version(),
                source_fingerprint: fingerprint.clone(),
                last_scanned_at: now.to_string(),
                workdir_normalized: String::new(),
                additions: None,
                deletions: None,
                files_changed: None,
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

    fn resume_plan(&self, session: &ActivitySession) -> ResumePlan {
        if session.source_missing || session.resume_kind != "cli" {
            return ResumePlan {
                kind: "none".to_string(),
                workdir: session.workdir.clone(),
                executable: None,
                args: Vec::new(),
                reason: "source unavailable".to_string(),
            };
        }
        match &session.resume_ref {
            Some(resume_ref) if !resume_ref.is_empty() => ResumePlan {
                kind: "cli".to_string(),
                executable: Some("kimi".to_string()),
                args: vec!["--session".to_string(), resume_ref.clone()],
                workdir: session.workdir.clone(),
                reason: String::new(),
            },
            _ => ResumePlan {
                kind: "none".to_string(),
                workdir: session.workdir.clone(),
                executable: None,
                args: Vec::new(),
                reason: "source unavailable".to_string(),
            },
        }
    }

    /// 正文在会话目录 agents/main/wire.jsonl：
    /// - 用户输入 = context.append_message 且 message.origin.kind=="user"
    /// - 助手回复优先取 append_message 的 assistant 消息；个别协议版本只落
    ///   流式 content.part 事件，此时回退聚合 part.text
    fn read_messages(&self, session: &ActivitySession) -> Option<ConversationContent> {
        let wire_path = self.wire_path(session)?;
        let parsed = read_jsonl_records(&wire_path).ok()?;
        if parsed.records.is_empty() {
            return Some(ConversationContent {
                messages: Vec::new(),
                truncated: false,
            });
        }
        let has_assistant_append = parsed.records.iter().any(|record| {
            record.get("type").and_then(Value::as_str) == Some("context.append_message")
                && record
                    .get("message")
                    .and_then(Value::as_object)
                    .and_then(|message| message.get("role"))
                    .and_then(Value::as_str)
                    == Some("assistant")
        });
        let mut messages: Vec<ConversationMessage> = Vec::new();
        // flush 后对称重置触发的「赋值未读」误报
        #[allow(unused_assignments)]
        let mut pending_text: Vec<String> = Vec::new();
        #[allow(unused_assignments)]
        let mut pending_at: Option<String> = None;

        macro_rules! flush_pending {
            () => {
                if !pending_text.is_empty() {
                    messages.push(ConversationMessage {
                        role: "assistant".to_string(),
                        text: pending_text.join("\n"),
                        timestamp: pending_at.clone(),
                        kind: "text".to_string(),
                    });
                    pending_text.clear();
                    // pending_at 与 pending_text 同步赋值，此处无需重置
                }
            };
        }

        for record in &parsed.records {
            let kind = record.get("type").and_then(Value::as_str);
            let timestamp = record.get("time").and_then(to_utc_iso);
            match kind {
                Some("context.append_message") => {
                    let Some(message) = record.get("message").and_then(Value::as_object) else {
                        continue;
                    };
                    let role = message.get("role").and_then(Value::as_str);
                    if role == Some("assistant") && has_assistant_append {
                        let text = content_text(message.get("content"));
                        if !text.is_empty() {
                            flush_pending!();
                            messages.push(ConversationMessage {
                                role: "assistant".to_string(),
                                text,
                                timestamp,
                                kind: "text".to_string(),
                            });
                        }
                        continue;
                    }
                    let origin_kind = message
                        .get("origin")
                        .and_then(Value::as_object)
                        .and_then(|origin| origin.get("kind"))
                        .and_then(Value::as_str);
                    if origin_kind == Some("user") && role == Some("user") {
                        let text = content_text(message.get("content"));
                        if !text.is_empty() {
                            flush_pending!();
                            messages.push(ConversationMessage {
                                role: "user".to_string(),
                                text,
                                timestamp,
                                kind: "text".to_string(),
                            });
                        }
                    }
                }
                Some("context.append_loop_event") if !has_assistant_append => {
                    let Some(event) = record.get("event").and_then(Value::as_object) else {
                        continue;
                    };
                    match event.get("type").and_then(Value::as_str) {
                        Some("content.part") => {
                            let part = event.get("part");
                            if part.and_then(Value::as_object).map(|part| {
                                part.get("type").and_then(Value::as_str) == Some("text")
                                    && part.get("text").and_then(Value::as_str).is_some_and(|t| !t.is_empty())
                            }) == Some(true)
                            {
                                if pending_at.is_none() {
                                    pending_at = timestamp.clone();
                                }
                                pending_text.push(
                                    part.and_then(|part| part.get("text"))
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_string(),
                                );
                            }
                        }
                        Some("step.end") | Some("turn.ended") => flush_pending!(),
                        _ => {}
                    }
                }
                Some("turn.ended") => flush_pending!(),
                _ => {}
            }
        }
        flush_pending!();
        Some(ConversationContent {
            messages,
            truncated: false,
        })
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

    fn write_lines(path: &Path, lines: &[String]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut file = fs::File::create(path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
    }

    #[test]
    fn scans_index_and_states() {
        let home = tempfile::tempdir().unwrap();
        let adapter = KimiCodeAdapter::new(home.path());
        let session_dir = home.path().join(".kimi-code/sessions/wm_1");
        write_lines(
            &adapter.index_path(),
            &[serde_json::json!({
                "sessionId": "wm_1",
                "sessionDir": "sessions/wm_1",
                "workDir": "/home/u/proj"
            })
            .to_string()],
        );
        write_lines(
            &session_dir.join("state.json"),
            &[serde_json::json!({
                "id": "wm_1",
                "cwd": "/home/u/proj",
                "title": "修复构建",
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T01:00:00Z",
                "archived": false
            })
            .to_string()],
        );
        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "wm_1");
        assert_eq!(session.workdir, "/home/u/proj");
        assert_eq!(session.title.as_deref(), Some("修复构建"));
        assert_eq!(session.title_source, "native");
        assert_eq!(session.resume_kind, "cli");
        assert_eq!(session.resume_ref.as_deref(), Some("wm_1"));
        assert_eq!(session.updated_at, "2026-01-01T01:00:00+00:00");

        let plan = adapter.resume_plan(session);
        assert_eq!(plan.kind, "cli");
        assert_eq!(plan.executable.as_deref(), Some("kimi"));
        assert_eq!(plan.args, vec!["--session", "wm_1"]);
    }

    #[test]
    fn parses_wire_messages_with_part_fallback() {
        let home = tempfile::tempdir().unwrap();
        let adapter = KimiCodeAdapter::new(home.path());
        let session_dir = home.path().join(".kimi-code/sessions/wm_2");
        write_lines(
            &adapter.index_path(),
            &[serde_json::json!({
                "sessionId": "wm_2",
                "sessionDir": "sessions/wm_2",
                "workDir": "/home/u/proj"
            })
            .to_string()],
        );
        write_lines(
            &session_dir.join("state.json"),
            &[serde_json::json!({
                "id": "wm_2",
                "cwd": "/home/u/proj",
                "title": "t",
                "updatedAt": "2026-01-01T01:00:00Z"
            })
            .to_string()],
        );
        // 协议版本 A：append_message 全量
        write_lines(
            &session_dir.join("agents/main/wire.jsonl"),
            &[
                serde_json::json!({"type":"context.append_message","time":1767225600,"message":{"role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":"先跑测试"}]}}).to_string(),
                serde_json::json!({"type":"context.append_message","time":1767225601,"message":{"role":"assistant","content":[{"type":"think","text":"..."},{"type":"text","text":"好的"}]}}).to_string(),
            ],
        );
        let scanned = adapter.scan(None, "now").unwrap();
        let content = adapter.read_messages(&scanned.sessions[0]).unwrap();
        assert_eq!(content.messages.len(), 2);
        assert_eq!(content.messages[0].text, "先跑测试");
        assert_eq!(content.messages[1].text, "好的"); // think 块跳过

        // 协议版本 B：只有流式 content.part（无 assistant append）→ 聚合
        write_lines(
            &session_dir.join("agents/main/wire.jsonl"),
            &[
                serde_json::json!({"type":"context.append_message","time":1767225600,"message":{"role":"user","origin":{"kind":"user"},"content":[{"type":"text","text":"继续"}]}}).to_string(),
                serde_json::json!({"type":"context.append_loop_event","time":1767225601,"event":{"type":"content.part","part":{"type":"text","text":"第一段"}}}).to_string(),
                serde_json::json!({"type":"context.append_loop_event","time":1767225602,"event":{"type":"content.part","part":{"type":"text","text":"第二段"}}}).to_string(),
                serde_json::json!({"type":"context.append_loop_event","time":1767225603,"event":{"type":"step.end"}}).to_string(),
            ],
        );
        let rescanned = adapter.scan(None, "now").unwrap();
        let content = adapter.read_messages(&rescanned.sessions[0]).unwrap();
        assert_eq!(content.messages.len(), 2);
        assert_eq!(content.messages[0].text, "继续");
        assert_eq!(content.messages[1].text, "第一段\n第二段");
        assert_eq!(content.messages[1].timestamp.as_deref(), Some("2026-01-01T00:00:01+00:00"));
    }
}

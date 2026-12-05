//! adapters/codebuddy.py 的 Rust 对应物（逐条对齐解析语义）。

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{fingerprint_paths, read_jsonl_records, to_utc_iso};
use super::{Adapter, ScanResult};

/// _blocks_text：拼接 input_text/output_text/text 块；字符串 content 直接返回。
fn blocks_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            let mut parts: Vec<&str> = Vec::new();
            for block in blocks {
                let block_type = block.get("type").and_then(Value::as_str);
                if !matches!(block_type, Some("input_text") | Some("output_text") | Some("text")) {
                    continue;
                }
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    if !text.is_empty() {
                        parts.push(text);
                    }
                }
            }
            parts.join("\n")
        }
        _ => String::new(),
    }
}

fn is_injected_user_text(text: &str) -> bool {
    ["<system-reminder>", "<system_warning>", "<command-", "<local-command", "Caveat:"]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// _latest_text：倒序找第一条 type==record_type 且字段非空的记录
fn latest_text(records: &[Value], record_type: &str, field: &str) -> Option<String> {
    for record in records.iter().rev() {
        if record.get("type").and_then(Value::as_str) != Some(record_type) {
            continue;
        }
        if let Some(value) = record.get(field).and_then(Value::as_str) {
            if !value.trim().is_empty() {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

pub struct CodeBuddyAdapter {
    home: PathBuf,
}

impl CodeBuddyAdapter {
    pub fn new(home: &Path) -> Self {
        CodeBuddyAdapter {
            home: home.to_path_buf(),
        }
    }

    fn projects_path(&self) -> PathBuf {
        self.home.join(".codebuddy/projects")
    }

    fn collect_jsonl(&self) -> Vec<PathBuf> {
        let root = self.projects_path();
        let mut out = Vec::new();
        collect_recursive(&root, &root, &mut out);
        out
    }
}

fn collect_recursive(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // 排除 subagents/（对齐 Python 的 parts 过滤）
            if let Ok(relative) = path.strip_prefix(root) {
                if relative.components().any(|component| {
                    component.as_os_str().to_string_lossy() == "subagents"
                }) {
                    continue;
                }
            }
            collect_recursive(&path, root, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
}

impl Adapter for CodeBuddyAdapter {
    fn source(&self) -> &'static str {
        "codebuddy"
    }

    fn adapter_version(&self) -> i64 {
        2
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![(self.projects_path(), true)]
    }

    fn discover(&self) -> AdapterStatus {
        AdapterStatus {
            source: self.source().to_string(),
            kind: if self.projects_path().is_dir() {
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
        let paths = self.collect_jsonl();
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
            let records_with_stamp: Vec<&Value> = parsed
                .records
                .iter()
                .filter(|item| !item.get("timestamp").unwrap_or(&Value::Null).is_null())
                .collect();
            if records_with_stamp.is_empty() {
                error_count += 1;
                continue;
            }
            let workdir = parsed
                .records
                .iter()
                .rev()
                .find_map(|item| item.get("cwd").and_then(Value::as_str))
                .unwrap_or_default();
            if workdir.is_empty() {
                error_count += 1;
                continue;
            }
            let session_id = records_with_stamp
                .first()
                .and_then(|item| item.get("sessionId"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(String::from)
                .unwrap_or_else(|| {
                    path.file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            // ai-title / summary 是 CodeBuddy 自己生成展示的标题，取最新一条
            let title = latest_text(&parsed.records, "ai-title", "aiTitle")
                .or_else(|| latest_text(&parsed.records, "summary", "summary"));
            let mut timestamps: Vec<f64> = Vec::new();
            for item in &records_with_stamp {
                if let Some(stamp) = item.get("timestamp").and_then(Value::as_f64) {
                    timestamps.push(stamp);
                }
            }
            let (Some(created), Some(updated)) = (
                timestamps.iter().cloned().reduce(f64::min),
                timestamps.iter().cloned().reduce(f64::max),
            ) else {
                error_count += 1;
                continue;
            };
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id: session_id.clone(),
                workdir: workdir.to_string(),
                title: title.clone(),
                title_source: if title.is_some() { "native" } else { "fallback" }.to_string(),
                created_at: match to_utc_iso(&serde_json::json!(created)) {
                    Some(stamp) => Some(stamp),
                    None => {
                        error_count += 1;
                        continue;
                    }
                },
                updated_at: match to_utc_iso(&serde_json::json!(updated)) {
                    Some(stamp) => stamp,
                    None => {
                        error_count += 1;
                        continue;
                    }
                },
                additions: None,
                deletions: None,
                files_changed: None,
                source_locator: path.to_string_lossy().into_owned(),
                resume_kind: "cli".to_string(),
                resume_ref: Some(session_id.clone()),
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

    fn resume_plan(&self, session: &ActivitySession) -> ResumePlan {
        if session.source_missing
            || session.resume_kind != "cli"
            || session.resume_ref.as_deref().is_none_or(str::is_empty)
        {
            return ResumePlan {
                kind: "none".to_string(),
                workdir: session.workdir.clone(),
                executable: None,
                args: Vec::new(),
                reason: "source unavailable".to_string(),
            };
        }
        ResumePlan {
            kind: "cli".to_string(),
            executable: Some("codebuddy".to_string()),
            args: vec!["--resume".to_string(), session.resume_ref.clone().unwrap_or_default()],
            workdir: session.workdir.clone(),
            reason: String::new(),
        }
    }

    /// type=="message" 且 role 为 user/assistant；content 是
    /// input_text/output_text 块数组。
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
            let role = record.get("role").and_then(Value::as_str);
            let Some(role @ ("user" | "assistant")) = role else {
                continue;
            };
            let text = blocks_text(record.get("content"));
            if text.is_empty() {
                continue;
            }
            if role == "user" && is_injected_user_text(&text) {
                continue;
            }
            let timestamp = match record.get("timestamp") {
                Some(value) if value.is_number() => to_utc_iso(value),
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
    fn scans_projects_and_reads_messages() {
        let home = tempfile::tempdir().unwrap();
        let adapter = CodeBuddyAdapter::new(home.path());
        let project = home.path().join(".codebuddy/projects/abc");
        fs::create_dir_all(&project).unwrap();
        let transcript = project.join("s1.jsonl");
        let mut file = fs::File::create(&transcript).unwrap();
        for line in [
            serde_json::json!({"type":"message","role":"user","timestamp":1767225600,"content":[{"type":"input_text","text":"<system-reminder>注入</system-reminder>"}]}),
            serde_json::json!({"type":"message","role":"user","timestamp":1767225601,"content":[{"type":"input_text","text":"继续任务"}]}),
            serde_json::json!({"type":"message","role":"assistant","timestamp":1767225602,"content":[{"type":"output_text","text":"好的"}]}),
            serde_json::json!({"type":"ai-title","aiTitle":"AI 生成的标题","timestamp":1767225603}),
            serde_json::json!({"type":"other","cwd":"/home/u/proj"}),
        ] {
            writeln!(file, "{line}").unwrap();
        }
        drop(file);
        // subagents 目录应被排除
        let sub = home.path().join(".codebuddy/projects/abc/subagents/x.jsonl");
        fs::create_dir_all(sub.parent().unwrap()).unwrap();
        fs::write(&sub, "{\"type\":\"message\",\"role\":\"user\",\"timestamp\":1,\"cwd\":\"/x\",\"content\":\"忽略\"}").unwrap();

        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "s1");
        assert_eq!(session.workdir, "/home/u/proj");
        assert_eq!(session.title.as_deref(), Some("AI 生成的标题"));
        assert_eq!(session.title_source, "native");
        assert_eq!(session.resume_kind, "cli");

        let content = adapter.read_messages(session).unwrap();
        assert_eq!(content.messages.len(), 2); // 注入行跳过
        assert_eq!(content.messages[0].text, "继续任务");
        assert_eq!(content.messages[1].text, "好的");
    }
}

//! adapters/claude_code.py 的 Rust 对应物（逐条对齐解析语义）。

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{format_iso, fingerprint_paths, read_jsonl_records, to_utc_iso};
use super::{Adapter, ScanResult};

pub struct ClaudeCodeAdapter {
    home: PathBuf,
}

impl ClaudeCodeAdapter {
    pub fn new(home: &Path) -> Self {
        ClaudeCodeAdapter {
            home: home.to_path_buf(),
        }
    }

    /// CLAUDE_CONFIG_DIR 重定向整个配置目录（含 projects/）
    fn config_root(&self) -> PathBuf {
        match std::env::var("CLAUDE_CONFIG_DIR") {
            Ok(value) if !value.is_empty() => PathBuf::from(value),
            _ => self.home.join(".claude"),
        }
    }

    fn root(&self) -> PathBuf {
        self.config_root().join("projects")
    }

    /// _transcript_metadata：(sessionId, cwd, created, updated, title)
    fn transcript_metadata(&self, path: &Path) -> Option<(String, String, Option<String>, String, Option<String>)> {
        let parsed = read_jsonl_records(path).ok()?;
        let mut session_id = String::new();
        let mut cwd = String::new();
        let mut title: Option<String> = None;
        let mut created: Option<String> = None;
        let mut updated: Option<String> = None;
        for record in &parsed.records {
            let kind = record.get("type").and_then(Value::as_str);
            let stamp = record.get("timestamp").and_then(to_utc_iso);
            if let Some(stamp) = stamp {
                created = created.or(Some(stamp.clone()));
                updated = Some(stamp);
            }
            if session_id.is_empty() {
                if let Some(value) = record.get("sessionId").and_then(Value::as_str) {
                    session_id = value.to_string();
                }
            }
            if cwd.is_empty() {
                if let Some(value) = record.get("cwd").and_then(Value::as_str) {
                    if !value.is_empty() {
                        cwd = value.to_string();
                    }
                }
            }
            if kind == Some("user") && title.is_none() {
                let content = record
                    .get("message")
                    .and_then(|message| message.as_object())
                    .and_then(|message| message.get("content"))
                    .cloned();
                let text = match &content {
                    Some(Value::String(text)) => Some(text.clone()),
                    Some(other) => {
                        let text = blocks_text(other);
                        if text.is_empty() {
                            None
                        } else {
                            Some(text)
                        }
                    }
                    None => None,
                };
                if let Some(text) = text {
                    if !text.is_empty() && !is_injected_user_text(&text) {
                        let folded = text.trim().replace('\n', " ");
                        let truncated: String = folded.chars().take(120).collect();
                        title = if truncated.is_empty() {
                            None
                        } else {
                            Some(truncated)
                        };
                    }
                }
            }
        }
        if updated.is_none() {
            let mtime = path.symlink_metadata().ok()?.modified().ok()?;
            updated = Some(format_iso(chrono::DateTime::<chrono::Utc>::from(mtime)));
        }
        Some((session_id, cwd, created, updated?, title))
    }
}

/// _blocks_text：content 数组中 type=="text" 且非空的块，按 \n 拼接。
fn blocks_text(content: &Value) -> String {
    let blocks = match content.as_array() {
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

/// _is_injected_user_text：过滤塞进 user 槽位的注入文本。
fn is_injected_user_text(text: &str) -> bool {
    [ "<system-reminder>", "<command-", "<local-command", "Caveat:", "<task-notification" ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

impl Adapter for ClaudeCodeAdapter {
    fn source(&self) -> &'static str {
        "claude-code"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![(self.root(), true)]
    }

    fn discover(&self) -> AdapterStatus {
        if !self.root().is_dir() {
            return AdapterStatus {
                source: self.source().to_string(),
                kind: "unavailable".to_string(),
                message: String::new(),
                record_count: 0,
                error_count: 0,
                last_scanned_at: None,
            };
        }
        AdapterStatus {
            source: self.source().to_string(),
            kind: "experimental".to_string(),
            message: "metadata parsed defensively; resume unverified".to_string(),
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
        // transcript 列表：projects/*/*.jsonl（一层目录）
        let mut transcript_paths: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(self.root()) {
            for project in entries.flatten() {
                if !project.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                if let Ok(files) = std::fs::read_dir(project.path()) {
                    for file in files.flatten() {
                        let path = file.path();
                        if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                            transcript_paths.push(path);
                        }
                    }
                }
            }
        }
        // 某个文件不可 stat：对齐 Python 版让 scan 抛异常 → kind=error
        let fingerprint = fingerprint_paths(&transcript_paths, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(discovery, Some(fingerprint)));
        }
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut error_count = 0usize;
        for path in &transcript_paths {
            let Some((session_id, cwd, created, updated, title)) = self.transcript_metadata(path)
            else {
                error_count += 1;
                continue;
            };
            if session_id.is_empty() || cwd.is_empty() {
                error_count += 1;
                continue;
            }
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id,
                workdir: cwd,
                updated_at: updated,
                workdir_normalized: String::new(),
                title: title.clone(),
                title_source: if title.is_some() { "fallback" } else { "missing" }.to_string(),
                created_at: created,
                additions: None,
                deletions: None,
                files_changed: None,
                source_locator: path.to_string_lossy().into_owned(),
                resume_kind: "none".to_string(),
                resume_ref: None,
                source_missing: false,
                archived: false,
                adapter_version: self.adapter_version(),
                source_fingerprint: fingerprint.clone(),
                last_scanned_at: now.to_string(),
            });
        }
        Ok(ScanResult {
            status: AdapterStatus {
                source: self.source().to_string(),
                kind: "experimental".to_string(),
                message: discovery.message,
                record_count: sessions.len() as u64,
                error_count: error_count as u64,
                last_scanned_at: None,
            },
            fingerprint: Some(fingerprint),
            sessions,
            changed: true,
        })
    }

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
            let kind = match record.get("type").and_then(Value::as_str) {
                Some(kind @ ("user" | "assistant")) => kind,
                _ => continue,
            };
            if record.get("isSidechain").and_then(Value::as_bool).unwrap_or(false)
                || record.get("isMeta").and_then(Value::as_bool).unwrap_or(false)
            {
                continue;
            }
            let message = match record.get("message").and_then(Value::as_object) {
                Some(message) => message,
                None => continue,
            };
            let content = message.get("content");
            let text = match content {
                Some(Value::String(text)) => text.clone(),
                Some(other) => blocks_text(other),
                None => String::new(),
            };
            if text.is_empty() {
                continue;
            }
            if kind == "user" && is_injected_user_text(&text) {
                continue;
            }
            let timestamp = record.get("timestamp").and_then(to_utc_iso);
            messages.push(ConversationMessage {
                role: if kind == "user" { "user" } else { "assistant" }.to_string(),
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
            reason: "Claude Code resume has not been verified".to_string(),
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

    /// CLAUDE_CONFIG_DIR 是进程级环境变量：涉及它的测试串行执行
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn write_transcript(dir: &Path, project: &str, name: &str, lines: &[String]) -> PathBuf {
        let project_dir = dir.join(project);
        fs::create_dir_all(&project_dir).unwrap();
        let path = project_dir.join(name);
        let mut file = fs::File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        path
    }

    fn make_adapter(home: &Path) -> ClaudeCodeAdapter {
        ClaudeCodeAdapter::new(home)
    }

    #[test]
    fn scans_transcripts_and_filters_injected_titles() {
        let _env_guard = ENV_LOCK.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        let adapter = make_adapter(home.path());
        let projects = home.path().join(".claude/projects");
        fs::create_dir_all(&projects).unwrap();

        let transcript = write_transcript(
            &projects,
            "-home-u-proj",
            "abc.jsonl",
            &[
                r#"{"type":"user","sessionId":"abc","cwd":"/home/u/proj","timestamp":"2026-01-01T00:00:00Z","message":{"content":"<system-reminder>注入文本</system-reminder>"}}"#.to_string(),
                r#"{"type":"user","sessionId":"abc","cwd":"/home/u/proj","timestamp":"2026-01-01T00:01:00Z","message":{"content":"帮我修一下构建\n第二行"}}"#.to_string(),
                r#"{"type":"assistant","sessionId":"abc","timestamp":"2026-01-01T00:02:00Z","message":{"content":[{"type":"text","text":"好的，先看报错。"}]}}"#.to_string(),
                "broken line".to_string(),
            ],
        );

        let result = adapter.scan(None, "2026-01-02T00:00:00+00:00").unwrap();
        assert!(result.changed);
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "abc");
        assert_eq!(session.workdir, "/home/u/proj");
        assert_eq!(
            session.updated_at,
            "2026-01-01T00:02:00+00:00"
        );
        assert_eq!(session.title.as_deref(), Some("帮我修一下构建 第二行"));
        assert_eq!(session.title_source, "fallback");
        assert_eq!(session.source_locator, transcript.to_string_lossy());
        assert_eq!(result.status.record_count, 1);
        // 指纹稳定：同输入第二次扫描跳过写库
        let again = adapter
            .scan(result.fingerprint.as_deref(), "2026-01-02T00:00:00+00:00")
            .unwrap();
        assert!(!again.changed);
        assert!(again.sessions.is_empty());

        // 正文解析：注入文本与坏行被过滤
        let content = adapter
            .read_messages(session)
            .expect("read_messages");
        assert_eq!(content.messages.len(), 2);
        assert_eq!(content.messages[0].role, "user");
        assert_eq!(content.messages[0].text, "帮我修一下构建\n第二行");
        assert_eq!(content.messages[1].role, "assistant");
        assert_eq!(content.messages[1].text, "好的，先看报错。");
    }

    #[test]
    fn unavailable_when_no_projects_dir() {
        let _env_guard = ENV_LOCK.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        let adapter = make_adapter(home.path());
        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.status.kind, "unavailable");
    }

    #[test]
    fn respects_claude_config_dir() {
        let _env_guard = ENV_LOCK.lock().unwrap();
        let custom = tempfile::tempdir().unwrap();
        std::env::set_var("CLAUDE_CONFIG_DIR", custom.path().to_str().unwrap());
        let home = tempfile::tempdir().unwrap();
        let adapter = make_adapter(home.path());
        let projects = custom.path().join("projects");
        fs::create_dir_all(&projects).unwrap();
        let result = adapter.scan(None, "now").unwrap();
        assert_ne!(result.status.kind, "unavailable");
        std::env::remove_var("CLAUDE_CONFIG_DIR");
    }
}

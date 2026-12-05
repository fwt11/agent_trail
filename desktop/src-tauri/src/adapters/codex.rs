//! adapters/codex.py 的 Rust 对应物（逐条对齐解析语义）。

use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{format_iso, fingerprint_paths, read_jsonl_records, to_utc_iso};
use super::sqlite_utils::{open_readonly, sqlite_error_status, sql_to_json};
use super::{Adapter, ScanResult};

/// _rollout_text：content 数组里 input_text/output_text/text 块拼接。
fn rollout_text(content: Option<&Value>) -> String {
    let blocks = match content.and_then(Value::as_array) {
        Some(blocks) => blocks,
        None => return String::new(),
    };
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

pub struct CodexAdapter {
    home: PathBuf,
}

impl CodexAdapter {
    pub fn new(home: &Path) -> Self {
        CodexAdapter {
            home: home.to_path_buf(),
        }
    }

    /// CODEX_HOME 优先（官方 codex-rs/utils/home-dir 行为）
    fn root(&self) -> PathBuf {
        match std::env::var("CODEX_HOME") {
            Ok(value) if !value.is_empty() => PathBuf::from(value),
            _ => self.home.join(".codex"),
        }
    }

    fn database_path(&self) -> PathBuf {
        self.root().join("state_5.sqlite")
    }

    fn sessions_path(&self) -> PathBuf {
        self.root().join("sessions")
    }

    /// _rollout_metadata：首个 type=="session_meta" 行的 {id, timestamp, cwd}
    fn rollout_metadata(path: &Path) -> Option<Value> {
        let raw = std::fs::read_to_string(path).ok()?;
        for line in raw.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let value: Value = serde_json::from_str(line).ok()?;
            if value.get("type").and_then(Value::as_str) != Some("session_meta") {
                continue;
            }
            let payload = value.get("payload")?;
            if !payload.is_object() {
                return None;
            }
            let mut filtered = serde_json::Map::new();
            if let Some(object) = payload.as_object() {
                for key in ["id", "timestamp", "cwd"] {
                    if let Some(field) = object.get(key) {
                        filtered.insert(key.to_string(), field.clone());
                    }
                }
            }
            return Some(Value::Object(filtered));
        }
        None
    }
}

impl Adapter for CodexAdapter {
    fn source(&self) -> &'static str {
        "codex"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![
            (self.database_path().parent().unwrap_or(Path::new("/")).to_path_buf(), false),
            (self.sessions_path(), true),
        ]
    }

    fn discover(&self) -> AdapterStatus {
        let available = self.database_path().is_file() || self.sessions_path().is_dir();
        AdapterStatus {
            source: self.source().to_string(),
            kind: if available { "ok" } else { "unavailable" }.to_string(),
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
        let database_path = self.database_path();
        let sessions_root = self.sessions_path();
        let mut rollout_paths: Vec<PathBuf> = Vec::new();
        if sessions_root.is_dir() {
            collect_jsonl(&sessions_root, &mut rollout_paths);
        }
        let mut fingerprint_inputs: Vec<PathBuf> = Vec::new();
        let wal = PathBuf::from(format!("{}-wal", database_path.to_string_lossy()));
        if database_path.is_file() {
            fingerprint_inputs.push(database_path.clone());
        }
        if wal.is_file() {
            fingerprint_inputs.push(wal);
        }
        fingerprint_inputs.extend(rollout_paths.iter().cloned());
        let fingerprint = fingerprint_paths(&fingerprint_inputs, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(discovery, Some(fingerprint)));
        }
        // DB 元数据：threads 表（列名/查询语句与 Python 版一致）。
        // DB 错误不走 Err 通道：对齐 Python 版返回 kind=error/incompatible 的
        // ScanResult（fingerprint=None，sessions 空）。
        let mut database_records: Vec<(SqlValue, SqlValue, SqlValue, SqlValue, SqlValue, SqlValue, SqlValue)> =
            Vec::new();
        if database_path.is_file() {
            let read_result = (|| -> rusqlite::Result<Vec<(SqlValue, SqlValue, SqlValue, SqlValue, SqlValue, SqlValue, SqlValue)>> {
                let connection = open_readonly(&database_path)?;
                let mut statement = connection.prepare(
                    "SELECT id, title, cwd, created_at, updated_at, rollout_path, archived FROM threads",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok((
                        row.get::<_, SqlValue>(0)?,
                        row.get::<_, SqlValue>(1)?,
                        row.get::<_, SqlValue>(2)?,
                        row.get::<_, SqlValue>(3)?,
                        row.get::<_, SqlValue>(4)?,
                        row.get::<_, SqlValue>(5)?,
                        row.get::<_, SqlValue>(6)?,
                    ))
                })?;
                rows.collect()
            })();
            match read_result {
                Ok(rows) => database_records = rows,
                Err(error) => {
                    return Ok(ScanResult {
                        status: sqlite_error_status(self.source(), &error),
                        fingerprint: None,
                        sessions: Vec::new(),
                        changed: true,
                    });
                }
            }
        }
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut error_count = 0usize;
        for (session_id, title, workdir, created, updated, rollout_path, archived) in
            &database_records
        {
            let session_id = json_text(session_id);
            let workdir_text = json_text(workdir);
            if workdir_text.is_empty() {
                error_count += 1;
                continue;
            }
            let title_text = match sql_to_json(title) {
                Value::String(text) if !text.is_empty() => Some(text),
                _ => None,
            };
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id,
                workdir: workdir_text,
                title: title_text.clone(),
                title_source: if title_text.is_some() { "native" } else { "fallback" }.to_string(),
                created_at: to_utc_iso(&sql_to_json(created)),
                updated_at: match to_utc_iso(&sql_to_json(updated)) {
                    Some(stamp) => stamp,
                    None => {
                        error_count += 1;
                        continue;
                    }
                },
                additions: None,
                deletions: None,
                files_changed: None,
                source_locator: json_text(rollout_path),
                resume_kind: "none".to_string(),
                resume_ref: None,
                archived: sql_to_json(archived).as_bool().unwrap_or(false),
                adapter_version: self.adapter_version(),
                source_fingerprint: fingerprint.clone(),
                last_scanned_at: now.to_string(),
                workdir_normalized: String::new(),
                source_missing: false,
            });
        }
        let known_ids: Vec<String> = database_records
            .iter()
            .map(|(id, ..)| json_text(id))
            .collect();
        for path in &rollout_paths {
            let Some(metadata) = Self::rollout_metadata(path) else {
                error_count += 1;
                continue;
            };
            let session_id = metadata
                .get("id")
                .map(|value| match value {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            if session_id.is_empty() || known_ids.iter().any(|id| *id == session_id) {
                continue;
            }
            let Some(cwd) = metadata.get("cwd").map(value_as_string).filter(|c| !c.is_empty())
            else {
                continue;
            };
            let mtime = path
                .symlink_metadata()
                .map_err(|error| format!("stat rollout: {error}"))?
                .modified()
                .map_err(|error| format!("mtime rollout: {error}"))?;
            let updated = format_iso(chrono::DateTime::<chrono::Utc>::from(mtime));
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id,
                workdir: cwd,
                title: None,
                title_source: "fallback".to_string(),
                created_at: metadata.get("timestamp").and_then(to_utc_iso),
                updated_at: updated,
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

    /// rollout JSONL 的 response_item + payload.type=="message"，
    /// developer/system 项与 <user_instructions> 等注入文本跳过。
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
            if record.get("type").and_then(Value::as_str) != Some("response_item") {
                continue;
            }
            let payload = record.get("payload").and_then(Value::as_object);
            let Some(payload) = payload else { continue };
            if payload.get("type").and_then(Value::as_str) != Some("message") {
                continue;
            }
            let role = payload.get("role").and_then(Value::as_str);
            let Some(role @ ("user" | "assistant")) = role else {
                continue;
            };
            let text = rollout_text(payload.get("content"));
            if text.is_empty() {
                continue;
            }
            if role == "user"
                && [ "<user_instructions>", "<environment_context>", "<permissions" ]
                    .iter()
                    .any(|prefix| text.starts_with(prefix))
            {
                continue;
            }
            let timestamp = record.get("timestamp").and_then(to_utc_iso);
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
            reason: "Codex requires an unverified directory-trust decision".to_string(),
        }
    }

    fn supports_content(&self) -> bool {
        true
    }
}

/// 递归收集 *.jsonl（对齐 glob("**/*.jsonl")）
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

/// SqlValue → 文本（Text 原样；数值走 JSON 表示）
fn json_text(value: &SqlValue) -> String {
    match value {
        SqlValue::Text(text) => text.clone(),
        other => sql_to_json(other).to_string(),
    }
}

fn value_as_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::fs;
    use std::io::Write;

    fn write_rollout(path: &Path, lines: &[String]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut file = fs::File::create(path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
    }

    #[test]
    fn scans_rollouts_without_database() {
        let home = tempfile::tempdir().unwrap();
        std::env::remove_var("CODEX_HOME");
        let adapter = CodexAdapter::new(home.path());
        let rollout = home
            .path()
            .join(".codex/sessions/2026/01/rollout-abc.jsonl");
        write_rollout(
            &rollout,
            &[
                serde_json::json!({"type":"session_meta","payload":{"id":"abc","timestamp":"2026-01-01T00:00:00Z","cwd":"/home/u/proj"}}).to_string(),
                serde_json::json!({"type":"response_item","timestamp":"2026-01-01T00:01:00Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<user_instructions>注入"}]}}).to_string(),
                serde_json::json!({"type":"response_item","timestamp":"2026-01-01T00:02:00Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"继续任务"}]}}).to_string(),
                serde_json::json!({"type":"response_item","timestamp":"2026-01-01T00:03:00Z","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"好的"}]}}).to_string(),
                serde_json::json!({"type":"response_item","payload":{"type":"message","role":"developer","content":[]}}).to_string(),
            ],
        );
        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "abc");
        assert_eq!(session.workdir, "/home/u/proj");
        assert!(session.title.is_none());

        let content = adapter.read_messages(session).unwrap();
        assert_eq!(content.messages.len(), 2);
        assert_eq!(content.messages[0].text, "继续任务"); // 注入行跳过
        assert_eq!(content.messages[1].text, "好的");
    }

    #[test]
    fn reads_threads_table_when_present() {
        let home = tempfile::tempdir().unwrap();
        std::env::remove_var("CODEX_HOME");
        let db_path = home.path().join(".codex/state_5.sqlite");
        fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let connection = Connection::open(&db_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE threads (id TEXT, title TEXT, cwd TEXT, created_at INTEGER,
                 updated_at INTEGER, rollout_path TEXT, archived INTEGER);
                 INSERT INTO threads VALUES ('db1', 'DB 会话', '/home/u/db', 1767225600,
                 1767229200, '/tmp/none.jsonl', 0);",
            )
            .unwrap();
        let adapter = CodexAdapter::new(home.path());
        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "db1");
        assert_eq!(session.title.as_deref(), Some("DB 会话"));
        assert_eq!(session.updated_at, "2026-01-01T01:00:00+00:00");
    }
}

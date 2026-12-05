//! adapters/opencode.py 的 Rust 对应物（逐条对齐解析语义）。
//!
//! 正文两种载体：
//! - DB 会话（locator=opencode.db）：message/part 表，data 列是 JSON
//! - legacy 会话（locator=storage/session/*.json）：storage/message/ + part/

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{fingerprint_paths, to_utc_iso};
use super::sqlite_utils::{open_readonly, sqlite_error_status, sql_to_json};
use super::{Adapter, ScanResult};

pub struct OpenCodeAdapter {
    home: PathBuf,
}

impl OpenCodeAdapter {
    pub fn new(home: &Path) -> Self {
        OpenCodeAdapter {
            home: home.to_path_buf(),
        }
    }

    /// OPENCODE_DATA 优先；Windows 走 LOCALAPPDATA；其余 ~/.local/share/opencode
    fn root(&self) -> PathBuf {
        if let Ok(override_dir) = std::env::var("OPENCODE_DATA") {
            if !override_dir.is_empty() {
                return PathBuf::from(override_dir);
            }
        }
        #[cfg(windows)]
        {
            let base = std::env::var("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|_| self.home.join("AppData").join("Local"));
            return base.join("opencode");
        }
        #[cfg(not(windows))]
        {
            self.home.join(".local/share/opencode")
        }
    }

    fn database_path(&self) -> PathBuf {
        self.root().join("opencode.db")
    }

    fn storage_path(&self) -> PathBuf {
        self.root().join("storage/session")
    }

    fn collect_legacy(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        collect_json_files(&self.storage_path(), &mut out);
        out
    }

    /// 数据库行 / legacy JSON 统一成 ActivitySession（对齐 _record；
    /// 缺 workdir 或 updated_at 视为坏行）
    #[allow(clippy::too_many_arguments)]
    fn build_record(
        &self,
        session_id: &str,
        workdir: Option<String>,
        title: Option<String>,
        created: Option<SqlValue>,
        updated: Option<SqlValue>,
        additions: Option<i64>,
        deletions: Option<i64>,
        files_changed: Option<i64>,
        archived: bool,
        locator: &Path,
        fingerprint: &str,
        now: &str,
    ) -> Result<ActivitySession, ()> {
        let workdir = workdir.filter(|value| !value.is_empty());
        let updated_raw = updated.clone();
        let (Some(workdir), Some(updated_raw)) = (workdir, updated_raw) else {
            return Err(());
        };
        let updated = to_utc_iso(&sql_to_json(&updated_raw)).ok_or(())?;
        let created = created
            .as_ref()
            .filter(|value| !matches!(value, SqlValue::Null))
            .map(|value| sql_to_json(value))
            .and_then(|value| to_utc_iso(&value));
        Ok(ActivitySession {
                    group_id: None,
            source: self.source().to_string(),
            session_id: session_id.to_string(),
            workdir,
            title: title.clone(),
            title_source: if title.is_some() { "native" } else { "fallback" }.to_string(),
            created_at: created,
            updated_at: updated,
            additions,
            deletions,
            files_changed,
            source_locator: locator.to_string_lossy().into_owned(),
            resume_kind: "cli".to_string(),
            resume_ref: Some(session_id.to_string()),
            archived,
            adapter_version: self.adapter_version(),
            source_fingerprint: fingerprint.to_string(),
            last_scanned_at: now.to_string(),
            workdir_normalized: String::new(),
            source_missing: false,
        })
    }

    fn messages_from_database(&self, session_id: &str) -> Option<ConversationContent> {
        let connection = open_readonly(&self.database_path()).ok()?;
        let mut statement = connection
            .prepare(
                "SELECT id, time_created, data FROM message \
                 WHERE session_id=? ORDER BY time_created",
            )
            .ok()?;
        let rows = statement
            .query_map([session_id], |row| {
                Ok((
                    row.get::<_, SqlValue>(0)?,
                    row.get::<_, Option<SqlValue>>(1)?,
                    row.get::<_, SqlValue>(2)?,
                ))
            })
            .ok()?;
        let rows = rows.collect::<Result<Vec<_>, _>>().ok()?;
        let mut part_statement = connection
            .prepare("SELECT message_id, data FROM part WHERE session_id=? ORDER BY time_created")
            .ok()?;
        let part_rows = part_statement
            .query_map([session_id], |row| {
                Ok((row.get::<_, SqlValue>(0)?, row.get::<_, SqlValue>(1)?))
            })
            .ok()?;
        let part_rows = part_rows.collect::<Result<Vec<_>, _>>().ok()?;
        let mut parts: HashMap<String, Vec<String>> = HashMap::new();
        for (message_id, raw) in part_rows {
            let Some(payload) = load_json(&raw) else { continue };
            let text = part_text(&payload);
            if !text.is_empty() {
                let key = sql_to_json(&message_id).to_string().trim_matches('"').to_string();
                parts.entry(key).or_default().push(text);
            }
        }
        let mut parsed_rows: Vec<(String, Option<SqlValue>, Value)> = Vec::new();
        for (message_id, created, raw) in rows {
            let Some(payload) = load_json(&raw) else { continue };
            parsed_rows.push((
                sql_to_json(&message_id).to_string().trim_matches('"').to_string(),
                created,
                payload,
            ));
        }
        Some(assemble(&parsed_rows, &parts, |created| {
            created
                .as_ref()
                .map(|value| sql_to_json(value))
                .and_then(|value| to_utc_iso(&value))
                .unwrap_or_default()
        }))
    }

    fn messages_from_storage(&self, session_id: &str) -> Option<ConversationContent> {
        let message_dir = self.root().join("storage/message").join(session_id);
        if !message_dir.is_dir() {
            return None;
        }
        let mut entries: Vec<(String, i64, Value)> = Vec::new();
        let Ok(reader) = std::fs::read_dir(&message_dir) else {
            return None;
        };
        for entry in reader.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(payload) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if !payload.is_object() {
                continue;
            }
            let created = payload
                .get("time")
                .and_then(|times| times.get("created"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64;
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            entries.push((name, created, payload));
        }
        entries.sort_by(|left, right| (left.1, &left.0).cmp(&(right.1, &right.0)));
        let part_root = self.root().join("storage/part");
        let mut parts: HashMap<String, Vec<String>> = HashMap::new();
        for (name, _created, payload) in &entries {
            let message_id = payload
                .get("id")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| name.clone());
            let mut texts: Vec<String> = Vec::new();
            let Ok(part_reader) = std::fs::read_dir(part_root.join(&message_id)) else {
                continue;
            };
            let mut part_paths: Vec<PathBuf> = part_reader.flatten().map(|entry| entry.path()).collect();
            part_paths.sort();
            for path in part_paths {
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let Ok(raw) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(blob) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                if !blob.is_object() {
                    continue;
                }
                let text = part_text(&blob);
                if !text.is_empty() {
                    texts.push(text);
                }
            }
            if !texts.is_empty() {
                parts.insert(message_id, texts);
            }
        }
        let rows: Vec<(String, Option<SqlValue>, Value)> = entries
            .iter()
            .map(|(name, created, payload)| {
                (
                    payload
                        .get("id")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| name.clone()),
                    Some(SqlValue::Integer(*created)),
                    payload.clone(),
                )
            })
            .collect();
        Some(assemble(&rows, &parts, |created| {
            created
                .as_ref()
                .map(|value| sql_to_json(value))
                .and_then(|value| to_utc_iso(&value))
                .unwrap_or_default()
        }))
    }
}

fn collect_json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_json_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
            out.push(path);
        }
    }
}

fn load_json(raw: &SqlValue) -> Option<Value> {
    match raw {
        SqlValue::Text(text) => serde_json::from_str::<Value>(text).ok(),
        other => {
            let value = sql_to_json(other);
            if value.is_object() {
                Some(value)
            } else {
                None
            }
        }
    }
}

/// synthetic 部件是 CLI 注入的系统文本，不属于对话正文。
fn part_text(payload: &Value) -> String {
    if payload.get("type").and_then(Value::as_str) != Some("text")
        || payload.get("synthetic").and_then(Value::as_bool).unwrap_or(false)
    {
        return String::new();
    }
    payload
        .get("text")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_default()
        .to_string()
}

fn assemble(
    rows: &[(String, Option<SqlValue>, Value)],
    parts: &HashMap<String, Vec<String>>,
    stamp_of: impl Fn(&Option<SqlValue>) -> String,
) -> ConversationContent {
    let mut messages: Vec<ConversationMessage> = Vec::new();
    for (message_id, created, payload) in rows {
        let role = payload.get("role").and_then(Value::as_str);
        let Some(role @ ("user" | "assistant")) = role else {
            continue;
        };
        let text = parts.get(message_id).map(|texts| texts.join("\n")).unwrap_or_default();
        if text.is_empty() {
            continue;
        }
        messages.push(ConversationMessage {
            role: role.to_string(),
            text,
            timestamp: Some(stamp_of(created)),
            kind: "text".to_string(),
        });
    }
    ConversationContent {
        messages,
        truncated: false,
    }
}

impl Adapter for OpenCodeAdapter {
    fn source(&self) -> &'static str {
        "opencode"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![
            (
                self.database_path()
                    .parent()
                    .unwrap_or(Path::new("/"))
                    .to_path_buf(),
                false,
            ),
            (self.storage_path(), true),
        ]
    }

    fn discover(&self) -> AdapterStatus {
        let available = self.database_path().is_file() || self.storage_path().is_dir();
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
        let legacy_paths = self.collect_legacy();
        let wal = PathBuf::from(format!("{}-wal", database_path.to_string_lossy()));
        let mut fingerprint_inputs: Vec<PathBuf> = Vec::new();
        if database_path.is_file() {
            fingerprint_inputs.push(database_path.clone());
        }
        if wal.is_file() {
            fingerprint_inputs.push(wal);
        }
        fingerprint_inputs.extend(legacy_paths.iter().cloned());
        let fingerprint = fingerprint_paths(&fingerprint_inputs, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(discovery, Some(fingerprint)));
        }
        // DB 会话
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut error_count = 0usize;
        let mut database_ids: Vec<String> = Vec::new();
        if database_path.is_file() {
            let read_result = (|| -> rusqlite::Result<Vec<ActivitySession>> {
                let connection = open_readonly(&database_path)?;
                let mut statement = connection.prepare(
                    "SELECT id, directory, title, time_created, time_updated, \
                     summary_additions, summary_deletions, summary_files, time_archived \
                     FROM session",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok((
                        row.get::<_, SqlValue>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<SqlValue>>(3)?,
                        row.get::<_, Option<SqlValue>>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                        row.get::<_, Option<i64>>(6)?,
                        row.get::<_, Option<i64>>(7)?,
                        row.get::<_, Option<SqlValue>>(8)?,
                    ))
                })?;
                let rows = rows.collect::<Result<Vec<_>, _>>()?;
                let mut built = Vec::new();
                for (id, directory, title, created, updated, additions, deletions, files_changed, archived) in rows {
                    let session_id = sql_to_json(&id).to_string().trim_matches('"').to_string();
                    database_ids.push(session_id.clone());
                    match self.build_record(
                        &session_id,
                        directory,
                        title,
                        created,
                        updated,
                        additions,
                        deletions,
                        files_changed,
                        !matches!(archived, None | Some(SqlValue::Null)),
                        &database_path,
                        &fingerprint,
                        now,
                    ) {
                        Ok(session) => built.push(session),
                        Err(()) => {}
                    }
                }
                Ok(built)
            })();
            match read_result {
                Ok(built) => {
                    sessions.extend(built);
                }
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
        // legacy storage 会话（跳过 DB 已有 id）
        for path in &legacy_paths {
            let Ok(raw) = std::fs::read_to_string(path) else {
                error_count += 1;
                continue;
            };
            let Ok(payload) = serde_json::from_str::<Value>(&raw) else {
                error_count += 1;
                continue;
            };
            let session_id = payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if session_id.is_empty() || database_ids.iter().any(|id| *id == session_id) {
                continue;
            }
            let times = payload.get("time").and_then(Value::as_object);
            let summary = payload.get("summary").and_then(Value::as_object);
            let (Some(_), Some(_)) = (times, summary) else {
                error_count += 1;
                continue;
            };
            let extract = |object: Option<&serde_json::Map<String, Value>>, key: &str| -> Option<SqlValue> {
                object.and_then(|object| object.get(key)).map(|value| match value {
                    Value::Number(number) if let Some(integer) = number.as_i64() => SqlValue::Integer(integer),
                    Value::Number(number) => SqlValue::Real(number.as_f64().unwrap_or(0.0)),
                    Value::String(text) => SqlValue::Text(text.clone()),
                    other => SqlValue::Text(other.to_string()),
                })
            };
            let additions = summary.and_then(|summary| summary.get("additions")).and_then(Value::as_i64);
            let deletions = summary.and_then(|summary| summary.get("deletions")).and_then(Value::as_i64);
            let files_changed = summary.and_then(|summary| summary.get("files")).and_then(Value::as_i64);
            match self.build_record(
                &session_id,
                payload.get("directory").and_then(Value::as_str).map(String::from),
                payload.get("title").and_then(Value::as_str).map(String::from),
                times.and_then(|times| extract(Some(times), "created")),
                times.and_then(|times| extract(Some(times), "updated")),
                additions,
                deletions,
                files_changed,
                payload.get("archived").and_then(Value::as_bool).unwrap_or(false),
                path,
                &fingerprint,
                now,
            ) {
                Ok(session) => sessions.push(session),
                Err(()) => error_count += 1,
            }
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
            executable: Some("opencode".to_string()),
            args: vec!["--session".to_string(), session.resume_ref.clone().unwrap_or_default()],
            workdir: session.workdir.clone(),
            reason: String::new(),
        }
    }

    fn read_messages(&self, session: &ActivitySession) -> Option<ConversationContent> {
        if session.source_locator.is_empty() {
            return None;
        }
        let path = PathBuf::from(&session.source_locator);
        if path == self.database_path() && path.is_file() {
            return self.messages_from_database(&session.session_id);
        }
        self.messages_from_storage(&session.session_id)
    }

    fn supports_content(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::fs;
    use std::io::Write;

    #[test]
    fn scans_db_sessions_and_reads_messages() {
        let home = tempfile::tempdir().unwrap();
        std::env::remove_var("OPENCODE_DATA");
        let adapter = OpenCodeAdapter::new(home.path());
        let db = home.path().join(".local/share/opencode/opencode.db");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let connection = Connection::open(&db).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE session (id TEXT, directory TEXT, title TEXT, time_created INTEGER,
                     time_updated INTEGER, summary_additions INTEGER, summary_deletions INTEGER,
                     summary_files INTEGER, time_archived INTEGER);
                CREATE TABLE message (id TEXT, session_id TEXT, time_created INTEGER, data TEXT);
                CREATE TABLE part (message_id TEXT, session_id TEXT, time_created INTEGER, data TEXT);
                INSERT INTO session VALUES ('oc1', '/home/u/oc', 'OC 会话', 1767225600000,
                    1767229200000, 1, 2, 3, NULL);
                INSERT INTO message VALUES ('m1', 'oc1', 1767225600000, '{\"role\":\"user\"}');
                INSERT INTO part VALUES ('m1', 'oc1', 1767225600000, '{\"type\":\"text\",\"text\":\"oc 提问\"}');
                INSERT INTO message VALUES ('m2', 'oc1', 1767225601000, '{\"role\":\"assistant\"}');
                INSERT INTO part VALUES ('m2', 'oc1', 1767225601000, '{\"type\":\"text\",\"synthetic\":true,\"text\":\"注入\"}');
                INSERT INTO part VALUES ('m2', 'oc1', 1767225602000, '{\"type\":\"text\",\"text\":\"oc 回答\"}');",
            )
            .unwrap();

        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "oc1");
        assert_eq!(session.additions, Some(1));
        assert_eq!(session.resume_kind, "cli");

        let content = adapter.read_messages(session).unwrap();
        assert_eq!(content.messages.len(), 2);
        assert_eq!(content.messages[0].text, "oc 提问");
        assert_eq!(content.messages[1].text, "oc 回答"); // synthetic 跳过
    }

    #[test]
    fn scans_legacy_storage_sessions() {
        let home = tempfile::tempdir().unwrap();
        std::env::remove_var("OPENCODE_DATA");
        let adapter = OpenCodeAdapter::new(home.path());
        let session_json = home
            .path()
            .join(".local/share/opencode/storage/session/proj/lg1.json");
        fs::create_dir_all(session_json.parent().unwrap()).unwrap();
        fs::write(
            &session_json,
            serde_json::json!({
                "id": "lg1", "directory": "/home/u/lg", "title": "legacy",
                "time": {"created": 1767225600000_i64, "updated": 1767229200000_i64},
                "summary": {"additions": 7, "deletions": 8, "files": 9},
            })
            .to_string(),
        )
        .unwrap();
        let message_json = home
            .path()
            .join(".local/share/opencode/storage/message/lg1/msg_1.json");
        fs::create_dir_all(message_json.parent().unwrap()).unwrap();
        fs::write(
            &message_json,
            serde_json::json!({"id": "m1", "role": "user", "time": {"created": 1767225600000_i64}}).to_string(),
        )
        .unwrap();
        let part_json = home
            .path()
            .join(".local/share/opencode/storage/part/m1/prt_1.json");
        fs::create_dir_all(part_json.parent().unwrap()).unwrap();
        let mut file = fs::File::create(&part_json).unwrap();
        writeln!(file, "{}", serde_json::json!({"type": "text", "text": "legacy 消息"})).unwrap();
        drop(file);

        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "lg1");
        assert_eq!(session.title.as_deref(), Some("legacy"));
        assert_eq!(session.additions, Some(7));

        let content = adapter.read_messages(session).unwrap();
        assert_eq!(content.messages.len(), 1);
        assert_eq!(content.messages[0].text, "legacy 消息");
    }
}

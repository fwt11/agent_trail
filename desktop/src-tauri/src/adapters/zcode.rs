//! adapters/zcode.py 的 Rust 对应物（逐条对齐解析语义）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{fingerprint_paths, to_utc_iso};
use super::sqlite_utils::{open_readonly, sqlite_error_status};
use super::{Adapter, ScanResult};

/// rusqlite 行值 → serde_json::Value（供 to_utc_iso 复用）
fn sql_to_json(value: &SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(number) => Value::from(*number),
        SqlValue::Real(number) => Value::from(*number),
        SqlValue::Text(text) => Value::from(text.clone()),
        SqlValue::Blob(blob) => {
            Value::String(String::from_utf8_lossy(blob).into_owned())
        }
    }
}

fn text_or_null(value: &SqlValue) -> Option<String> {
    match value {
        SqlValue::Text(text) if !text.is_empty() => Some(text.clone()),
        _ => None,
    }
}

/// DB 时间值（可为 NULL/int/float/str）→ 归一化 UTC ISO；NULL/坏值返回 None。
fn json_stamp(value: &SqlValue) -> Option<String> {
    let converted = sql_to_json(value);
    if converted.is_null() {
        None
    } else {
        to_utc_iso(&converted)
    }
}

/// _part_texts：part.data JSON 里 type=="text" 的正文。
fn part_texts(raw: &str) -> Vec<String> {
    let Ok(payload) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    if payload.get("type").and_then(Value::as_str) != Some("text") {
        return Vec::new();
    }
    match payload.get("text").and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() => vec![text.to_string()],
        _ => Vec::new(),
    }
}

fn is_injected_user_text(text: &str) -> bool {
    [ "<system-reminder>", "<task-notification", "<environment_context>" ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

#[derive(Default, Clone)]
struct CliRecord {
    workdir: String,
    title: Option<String>,
    additions: Option<i64>,
    deletions: Option<i64>,
    files_changed: Option<i64>,
    created_at: Option<String>,
    updated_at: Option<String>,
    archived: bool,
}

#[derive(Default, Clone)]
struct TaskRecord {
    workdir: String,
    title: Option<String>,
    created_at: Option<String>,
    updated_at: Option<String>,
    archived: bool,
}

pub struct ZCodeAdapter {
    home: PathBuf,
}

impl ZCodeAdapter {
    pub fn new(home: &Path) -> Self {
        ZCodeAdapter {
            home: home.to_path_buf(),
        }
    }

    fn cli_path(&self) -> PathBuf {
        self.home.join(".zcode/cli/db/db.sqlite")
    }

    fn tasks_path(&self) -> PathBuf {
        self.home.join(".zcode/v2/tasks-index.sqlite")
    }

    fn cli_records(&self) -> rusqlite::Result<BTreeMap<String, CliRecord>> {
        let connection = open_readonly(&self.cli_path())?;
        let mut statement = connection.prepare(
            "SELECT id, directory, title, summary_additions, summary_deletions, \
             summary_files, time_created, time_updated, time_archived FROM session",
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
                row.get::<_, SqlValue>(7)?,
                row.get::<_, SqlValue>(8)?,
            ))
        })?;
        let mut records = BTreeMap::new();
        for row in rows {
            let (id, directory, title, additions, deletions, files_changed, created, updated, archived) = row?;
            records.insert(
                sql_to_json(&id).to_string().trim_matches('"').to_string(),
                CliRecord {
                    workdir: match &directory {
                        SqlValue::Text(text) => text.clone(),
                        other => sql_to_json(other).to_string(),
                    },
                    title: text_or_null(&title),
                    additions: match additions {
                        SqlValue::Integer(number) => Some(number),
                        _ => None,
                    },
                    deletions: match deletions {
                        SqlValue::Integer(number) => Some(number),
                        _ => None,
                    },
                    files_changed: match files_changed {
                        SqlValue::Integer(number) => Some(number),
                        _ => None,
                    },
                    created_at: json_stamp(&created),
                    updated_at: json_stamp(&updated),
                    archived: !matches!(archived, SqlValue::Null),
                },
            );
        }
        Ok(records)
    }

    fn task_records(&self) -> rusqlite::Result<BTreeMap<String, TaskRecord>> {
        let connection = open_readonly(&self.tasks_path())?;
        let mut statement = connection.prepare(
            "SELECT task_id, workspace_path, title, created_at, updated_at, \
             archived, deleted FROM tasks",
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
        let mut records = BTreeMap::new();
        for row in rows {
            let (task_id, workspace, title, created, updated, archived, deleted) = row?;
            records.insert(
                sql_to_json(&task_id).to_string().trim_matches('"').to_string(),
                TaskRecord {
                    workdir: match &workspace {
                        SqlValue::Text(text) => text.clone(),
                        other => sql_to_json(other).to_string(),
                    },
                    title: text_or_null(&title),
                    created_at: json_stamp(&created),
                    updated_at: json_stamp(&updated),
                    // Python: bool(archived or deleted)——INTEGER 0/1 语义
                    archived: sql_to_json(&archived).as_bool().unwrap_or(false)
                        || sql_to_json(&deleted).as_bool().unwrap_or(false),
                },
            );
        }
        Ok(records)
    }
}

impl Adapter for ZCodeAdapter {
    fn source(&self) -> &'static str {
        "zcode"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![
            (
                self.cli_path().parent().unwrap_or(Path::new("/")).to_path_buf(),
                false,
            ),
            (
                self.tasks_path().parent().unwrap_or(Path::new("/")).to_path_buf(),
                false,
            ),
        ]
    }

    fn discover(&self) -> AdapterStatus {
        let available = self.cli_path().is_file() || self.tasks_path().is_file();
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
        let cli_path = self.cli_path();
        let tasks_path = self.tasks_path();
        let mut paths: Vec<PathBuf> = Vec::new();
        for database in [cli_path.clone(), tasks_path.clone()] {
            if database.is_file() {
                paths.push(database.clone());
                let wal = PathBuf::from(format!("{}-wal", database.to_string_lossy()));
                if wal.is_file() {
                    paths.push(wal);
                }
            }
        }
        let fingerprint = fingerprint_paths(&paths, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(discovery, Some(fingerprint)));
        }
        let cli_records = if cli_path.is_file() {
            match self.cli_records() {
                Ok(records) => records,
                Err(error) => {
                    return Ok(ScanResult {
                        status: sqlite_error_status(self.source(), &error),
                        fingerprint: None,
                        sessions: Vec::new(),
                        changed: true,
                    });
                }
            }
        } else {
            BTreeMap::new()
        };
        let task_records = if tasks_path.is_file() {
            match self.task_records() {
                Ok(records) => records,
                Err(error) => {
                    return Ok(ScanResult {
                        status: sqlite_error_status(self.source(), &error),
                        fingerprint: None,
                        sessions: Vec::new(),
                        changed: true,
                    });
                }
            }
        } else {
            BTreeMap::new()
        };
        let mut session_ids: Vec<&String> = cli_records
            .keys()
            .chain(task_records.keys())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        session_ids.sort();
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut error_count = 0usize;
        for session_id in session_ids {
            let cli = cli_records.get(session_id);
            let task = task_records.get(session_id);
            let workdir = cli
                .map(|c| c.workdir.as_str())
                .filter(|text| !text.is_empty())
                .or_else(|| task.map(|t| t.workdir.as_str()).filter(|text| !text.is_empty()));
            let updated = cli
                .and_then(|c| c.updated_at.clone())
                .filter(|text| !text.is_empty())
                .or_else(|| {
                    task.and_then(|t| t.updated_at.clone()).filter(|text| !text.is_empty())
                });
            let (Some(workdir), Some(updated_at)) = (workdir, updated) else {
                error_count += 1;
                continue;
            };
            let title = cli
                .and_then(|c| c.title.clone())
                .or_else(|| task.and_then(|t| t.title.clone()));
            let mut created_values: Vec<String> = Vec::new();
            if let Some(created) = cli.and_then(|c| c.created_at.clone()) {
                created_values.push(created);
            }
            if let Some(created) = task.and_then(|t| t.created_at.clone()) {
                created_values.push(created);
            }
            let created_at = created_values.iter().min().cloned();
            // updated_at 取两侧归一化 ISO 串的最大值（对齐 Python max(...)）
            let mut updated_values: Vec<String> = Vec::new();
            if let Some(value) = cli.and_then(|c| c.updated_at.clone()) {
                updated_values.push(value);
            }
            if let Some(value) = task.and_then(|t| t.updated_at.clone()) {
                updated_values.push(value);
            }
            let updated_max = updated_values.iter().max().cloned().unwrap_or(updated_at);
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id: session_id.clone(),
                workdir: workdir.to_string(),
                title: title.clone(),
                title_source: if title.is_some() { "native" } else { "fallback" }.to_string(),
                created_at,
                updated_at: updated_max,
                additions: cli.and_then(|c| c.additions),
                deletions: cli.and_then(|c| c.deletions),
                files_changed: cli.and_then(|c| c.files_changed),
                source_locator: if cli.is_some() {
                    cli_path.to_string_lossy().into_owned()
                } else {
                    tasks_path.to_string_lossy().into_owned()
                },
                resume_kind: "none".to_string(),
                resume_ref: None,
                archived: cli.map(|c| c.archived).unwrap_or(false)
                    || task.map(|t| t.archived).unwrap_or(false),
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

    /// 正文在 CLI 库 message/part 表；任务索引库没有这两张表 → 查询报错后
    /// 诚实返回 None。synthetic 与 visibility=="model-only" 是系统注入，跳过。
    fn read_messages(&self, session: &ActivitySession) -> Option<ConversationContent> {
        if session.source_locator.is_empty() {
            return None;
        }
        let path = PathBuf::from(&session.source_locator);
        if !path.is_file() {
            return None;
        }
        let connection = open_readonly(&path).ok()?;
        let message_rows: Vec<(SqlValue, SqlValue, SqlValue)> = {
            let Ok(mut statement) = connection.prepare(
                "SELECT id, time_created, data FROM message WHERE session_id=? ORDER BY sequence",
            ) else {
                return None;
            };
            let Ok(rows) = statement.query_map([session.session_id.as_str()], |row| {
                Ok((
                    row.get::<_, SqlValue>(0)?,
                    row.get::<_, SqlValue>(1)?,
                    row.get::<_, SqlValue>(2)?,
                ))
            }) else {
                return None;
            };
            rows.collect::<Result<Vec<_>, _>>().ok()?
        };
        let part_rows: Vec<(SqlValue, SqlValue)> = {
            let Ok(mut statement) = connection.prepare(
                "SELECT message_id, data FROM part WHERE session_id=? ORDER BY sequence",
            ) else {
                return None;
            };
            let Ok(rows) = statement.query_map([session.session_id.as_str()], |row| {
                Ok((row.get::<_, SqlValue>(0)?, row.get::<_, SqlValue>(1)?))
            }) else {
                return None;
            };
            rows.collect::<Result<Vec<_>, _>>().ok()?
        };
        let mut parts: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (message_id, raw) in part_rows {
            if let SqlValue::Text(text) = &raw {
                let texts = part_texts(text);
                if !texts.is_empty() {
                    let key = sql_to_json(&message_id).to_string().trim_matches('"').to_string();
                    parts.entry(key).or_default().extend(texts);
                }
            }
        }
        let mut messages: Vec<ConversationMessage> = Vec::new();
        for (message_id, time_created, raw) in message_rows {
            let SqlValue::Text(text) = &raw else {
                continue;
            };
            let Ok(payload) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if !payload.is_object() {
                continue;
            }
            let role = payload.get("role").and_then(Value::as_str);
            let Some(role @ ("user" | "assistant")) = role else {
                continue;
            };
            if payload.get("synthetic").and_then(Value::as_bool).unwrap_or(false)
                || payload.get("visibility").and_then(Value::as_str) == Some("model-only")
            {
                continue;
            }
            let key = sql_to_json(&message_id).to_string().trim_matches('"').to_string();
            let joined = parts.get(&key).map(|texts| texts.join("\n")).unwrap_or_default();
            if joined.is_empty() {
                continue;
            }
            if role == "user" && is_injected_user_text(&joined) {
                continue;
            }
            let stamp = payload
                .get("time")
                .and_then(|times| times.get("created"))
                .filter(|created| created.is_number())
                .cloned()
                .unwrap_or(sql_to_json(&time_created));
            let timestamp = match &stamp {
                value if value.is_number() => to_utc_iso(value),
                _ => None,
            };
            messages.push(ConversationMessage {
                role: role.to_string(),
                text: joined,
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
            reason: "ZCode resume route is not verified".to_string(),
        }
    }

    fn supports_content(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    fn make_cli_db(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let connection = rusqlite::Connection::open(path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE session (id TEXT, directory TEXT, title TEXT,
                     summary_additions INTEGER, summary_deletions INTEGER, summary_files INTEGER,
                     time_created INTEGER, time_updated INTEGER, time_archived INTEGER);
                 CREATE TABLE message (id TEXT, session_id TEXT, sequence INTEGER,
                     time_created INTEGER, data TEXT);
                 CREATE TABLE part (message_id TEXT, session_id TEXT, sequence INTEGER, data TEXT);
                 INSERT INTO session VALUES ('zs', '/home/u/proj', '工作会话', 3, 1, 2,
                     1767225600000, 1767229200000, NULL);
                 INSERT INTO message VALUES ('m1', 'zs', 1, 1767225600000,
                     '{\"role\":\"user\",\"time\":{\"created\":1767225600000}}');
                 INSERT INTO part VALUES ('m1', 'zs', 1, '{\"type\":\"text\",\"text\":\"继续写 presets.js\"}');
                 INSERT INTO message VALUES ('m2', 'zs', 2, 1767226200000,
                     '{\"role\":\"assistant\",\"time\":{\"created\":1767226200000}}');
                 INSERT INTO part VALUES ('m2', 'zs', 1, '{\"type\":\"text\",\"text\":\"好的\"}');
                 INSERT INTO message VALUES ('m3', 'zs', 3, 1767226800000,
                     '{\"role\":\"user\",\"synthetic\":true,\"time\":{\"created\":1767226800000}}');
                 INSERT INTO part VALUES ('m3', 'zs', 1, '{\"type\":\"text\",\"text\":\"<system-reminder>注入</system-reminder>\"}');
                 ",
            )
            .unwrap();
    }

    #[test]
    fn scans_and_reads_messages() {
        let home = tempfile::tempdir().unwrap();
        let adapter = ZCodeAdapter::new(home.path());
        make_cli_db(&home.path().join(".zcode/cli/db/db.sqlite"));

        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.session_id, "zs");
        assert_eq!(session.workdir, "/home/u/proj");
        assert_eq!(session.title.as_deref(), Some("工作会话"));
        assert_eq!(session.additions, Some(3));
        assert_eq!(session.updated_at, "2026-01-01T01:00:00+00:00");

        let content = adapter.read_messages(session).unwrap();
        assert_eq!(content.messages.len(), 2); // synthetic 行跳过
        assert_eq!(content.messages[0].text, "继续写 presets.js");
        assert_eq!(content.messages[0].timestamp.as_deref(), Some("2026-01-01T00:00:00+00:00"));
        assert_eq!(content.messages[1].text, "好的");

        // 指纹去重
        let again = adapter.scan(result.fingerprint.as_deref(), "now").unwrap();
        assert!(!again.changed);
    }

    #[test]
    fn unavailable_without_databases() {
        let home = tempfile::tempdir().unwrap();
        let adapter = ZCodeAdapter::new(home.path());
        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.status.kind, "unavailable");
    }

    #[test]
    fn merges_task_records() {
        let home = tempfile::tempdir().unwrap();
        let adapter = ZCodeAdapter::new(home.path());
        make_cli_db(&home.path().join(".zcode/cli/db/db.sqlite"));
        let tasks = home.path().join(".zcode/v2/tasks-index.sqlite");
        std::fs::create_dir_all(tasks.parent().unwrap()).unwrap();
        let connection = rusqlite::Connection::open(&tasks).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE tasks (task_id TEXT, workspace_path TEXT, title TEXT,
                     created_at INTEGER, updated_at INTEGER, archived INTEGER, deleted INTEGER);
                 INSERT INTO tasks VALUES ('zt', '/home/u/other', '任务会话',
                     1767230000000, 1767232000000, NULL, NULL);",
            )
            .unwrap();
        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 2); // zs（cli）+ zt（task）
        let zt = result.sessions.iter().find(|s| s.session_id == "zt").unwrap();
        assert_eq!(zt.source_locator, tasks.to_string_lossy());
        assert_eq!(zt.title.as_deref(), Some("任务会话"));
        let zs = result.sessions.iter().find(|s| s.session_id == "zs").unwrap();
        assert!(zs.source_locator.ends_with("db.sqlite"));
    }
}

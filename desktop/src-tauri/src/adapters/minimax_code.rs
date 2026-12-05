//! adapters/minimax_code.py 的 Rust 对应物（逐条对齐解析语义）。
//!
//! local_runtime_message_rows 语义（真机 2026-11 确认）：
//! - msg_type==1 是回合的最终展示消息（mt2 是逐步中间消息，量极大且重复）
//! - source='api' 是真实用户/助手消息；'background-task' 是后台任务通知
//!   （user 角色，保留可读）；questionnaire/thread-goal 等是系统噪声

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use crate::models::{
    ActivitySession, AdapterStatus, ConversationContent, ConversationMessage, ResumePlan,
};
use super::jsonl_utils::{fingerprint_paths, to_utc_iso};
use super::sqlite_utils::{open_readonly, sqlite_error_status, sql_to_json};
use super::{Adapter, ScanResult};

const MESSAGE_SOURCES: &[&str] = &["api", "background-task"];

/// SqlValue → 文本（Python str() 宽松语义；NULL 除外）
fn json_text(value: &SqlValue) -> String {
    match value {
        SqlValue::Text(text) => text.clone(),
        SqlValue::Null => String::new(),
        other => sql_to_json(other).to_string(),
    }
}

pub struct MiniMaxCodeAdapter {
    home: PathBuf,
}

impl MiniMaxCodeAdapter {
    pub fn new(home: &Path) -> Self {
        MiniMaxCodeAdapter {
            home: home.to_path_buf(),
        }
    }

    fn database_path(&self) -> PathBuf {
        self.home.join(".minimax/v2/sqlite/runtime-state.sqlite")
    }

    /// local_runtime_turn_diffs 的逐会话增量统计（表缺失 → 空）
    fn statistics(connection: &Connection) -> HashMap<String, (i64, i64, i64)> {
        let Ok(mut statement) = connection.prepare(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='local_runtime_turn_diffs'",
        ) else {
            return HashMap::new();
        };
        let exists = statement.query_row([], |_| Ok(())).is_ok();
        if !exists {
            return HashMap::new();
        }
        let Ok(mut statement) = connection
            .prepare("SELECT session_id, file_changes_json FROM local_runtime_turn_diffs")
        else {
            return HashMap::new();
        };
        let Ok(rows) = statement.query_map([], |row| {
            Ok((
                row.get::<_, SqlValue>(0)?,
                row.get::<_, SqlValue>(1)?,
            ))
        }) else {
            return HashMap::new();
        };
        let mut statistics: HashMap<String, (i64, i64, i64)> = HashMap::new();
        for row in rows.flatten() {
            let (session_id, raw) = row;
            let SqlValue::Text(raw_text) = raw else { continue };
            let Ok(changes) = serde_json::from_str::<Value>(&raw_text) else {
                continue;
            };
            let Some(changes) = changes.as_array() else { continue };
            let key = sql_to_json(&session_id).to_string().trim_matches('"').to_string();
            let totals = statistics.entry(key).or_insert((0, 0, 0));
            for change in changes {
                let Some(change) = change.as_object() else { continue };
                for field in ["additions", "deletions"] {
                    if let Some(value) = change.get(field).and_then(Value::as_f64) {
                        if field == "additions" {
                            totals.0 += value as i64;
                        } else {
                            totals.1 += value as i64;
                        }
                    }
                }
                totals.2 += 1;
            }
        }
        statistics
    }
}

impl Adapter for MiniMaxCodeAdapter {
    fn source(&self) -> &'static str {
        "minimax-code"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![(
            self.database_path()
                .parent()
                .unwrap_or(Path::new("/"))
                .to_path_buf(),
            false,
        )]
    }

    fn discover(&self) -> AdapterStatus {
        AdapterStatus {
            source: self.source().to_string(),
            kind: if self.database_path().is_file() {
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
        let database_path = self.database_path();
        let wal = PathBuf::from(format!("{}-wal", database_path.to_string_lossy()));
        let mut fingerprint_inputs = vec![database_path.clone()];
        if wal.is_file() {
            fingerprint_inputs.push(wal);
        }
        let fingerprint = fingerprint_paths(&fingerprint_inputs, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(discovery, Some(fingerprint)));
        }
        struct Row {
            session_id: SqlValue,
            workdir: Option<SqlValue>,
            project_workdir: Option<SqlValue>,
            title: Option<SqlValue>,
            created: Option<String>,
            updated: String,
            archived: bool,
            project_id: Option<SqlValue>,
            parent_session_id: bool,
        }
        let read_result: rusqlite::Result<(Vec<Row>, HashMap<String, String>, HashMap<String, (i64, i64, i64)>)> = (|| {
            let connection = open_readonly(&database_path)?;
            let mut statement = connection.prepare(
                "SELECT session_id, workspace_dir, project_workspace_dir, title, \
                 created_at_ms, updated_at_ms, archived, project_id, parent_session_id \
                 FROM local_runtime_sessions",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(Row {
                    session_id: row.get::<_, SqlValue>(0)?,
                    workdir: row.get::<_, Option<SqlValue>>(1)?,
                    project_workdir: row.get::<_, Option<SqlValue>>(2)?,
                    title: row.get::<_, Option<SqlValue>>(3)?,
                    created: row
                        .get::<_, Option<SqlValue>>(4)?
                        .map(|value| sql_to_json(&value))
                        .and_then(|value| to_utc_iso(&value)),
                    updated: row
                        .get::<_, Option<SqlValue>>(5)?
                        .map(|value| sql_to_json(&value))
                        .and_then(|value| to_utc_iso(&value))
                        .unwrap_or_default(),
                    archived: row.get::<_, Option<i64>>(6)?.unwrap_or(0) != 0,
                    project_id: row.get::<_, Option<SqlValue>>(7)?,
                    parent_session_id: row
                        .get::<_, Option<SqlValue>>(8)?
                        .map(|value| !matches!(value, SqlValue::Null))
                        .unwrap_or(false),
                })
            })?;
            let sessions: Vec<Row> = rows.collect::<Result<Vec<_>, _>>()?;
            let mut project_paths = HashMap::new();
            {
                let mut statement = connection
                    .prepare("SELECT project_id, workspace_dir FROM local_runtime_projects")?;
                let mapped = statement.query_map([], |row| {
                    Ok((
                        row.get::<_, SqlValue>(0)?,
                        row.get::<_, Option<SqlValue>>(1)?,
                    ))
                })?;
                for row in mapped.flatten() {
                    // Python dict() 语义：非 NULL 的值都收进来（str() 宽松转换）
                    if !matches!(row.1, Some(SqlValue::Null) | None) {
                        project_paths.insert(json_text(&row.0), json_text(&row.1.unwrap()));
                    }
                }
            }
            let statistics = Self::statistics(&connection);
            Ok((sessions, project_paths, statistics))
        })();
        let (rows, project_paths, statistics) = match read_result {
            Ok(value) => value,
            Err(error) => {
                return Ok(ScanResult {
                    status: sqlite_error_status(self.source(), &error),
                    fingerprint: None,
                    sessions: Vec::new(),
                    changed: true,
                });
            }
        };
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut error_count = 0usize;
        for row in rows {
            let session_id = json_text(&row.session_id);
            let workdir = row
                .workdir
                .as_ref()
                .map(json_text)
                .filter(|value| !value.is_empty() && value != "None")
                .or_else(|| {
                    row.project_workdir
                        .as_ref()
                        .map(json_text)
                        .filter(|value| !value.is_empty() && value != "None")
                })
                .or_else(|| {
                    row.project_id
                        .as_ref()
                        .map(json_text)
                        .and_then(|id| project_paths.get(&id).cloned())
                })
                .unwrap_or_default();
            if session_id.is_empty() || workdir.is_empty() {
                error_count += 1;
                continue;
            }
            let Some(updated) = (if row.updated.is_empty() {
                None
            } else {
                Some(row.updated.clone())
            }) else {
                error_count += 1;
                continue;
            };
            let stats = statistics.get(&session_id).copied();
            // Python: str(title) if title else None（NULL/空串/0 均视为无标题）
            let title = row.title.as_ref().and_then(|value| {
                let converted = sql_to_json(value);
                match &converted {
                    Value::Null => None,
                    Value::String(s) if s.is_empty() => None,
                    Value::Number(n) if n.as_f64() == Some(0.0) => None,
                    _ => Some(match converted {
                        Value::String(s) => s,
                        other => other.to_string(),
                    }),
                }
            });
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id,
                workdir,
                title: title.clone(),
                title_source: if title.is_some() { "native" } else { "fallback" }.to_string(),
                created_at: row.created.clone(),
                updated_at: updated,
                additions: stats.map(|stats| stats.0),
                deletions: stats.map(|stats| stats.1),
                files_changed: stats.map(|stats| stats.2),
                source_locator: database_path.to_string_lossy().into_owned(),
                resume_kind: if row.parent_session_id {
                    "none".to_string()
                } else {
                    "cli".to_string()
                },
                resume_ref: if row.parent_session_id {
                    None
                } else {
                    Some(sql_to_json(&row.session_id).to_string().trim_matches('"').to_string())
                },
                archived: row.archived,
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

    /// local_runtime_message_rows：role ∈ user/assistant 且
    /// source ∈ api/background-task，msg_type==1 的最终消息。
    fn read_messages(&self, session: &ActivitySession) -> Option<ConversationContent> {
        if session.source_locator.is_empty() {
            return None;
        }
        let path = PathBuf::from(&session.source_locator);
        if !path.is_file() {
            return None;
        }
        let connection = open_readonly(&path).ok()?;
        let Ok(mut statement) = connection.prepare(
            "SELECT role, source, created_at_ms, data_json \
             FROM local_runtime_message_rows WHERE session_id=? ORDER BY id",
        ) else {
            return None;
        };
        let Ok(rows) = statement.query_map(
            [session.session_id.as_str()],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<SqlValue>>(2)?,
                    row.get::<_, Option<SqlValue>>(3)?,
                ))
            },
        ) else {
            return None;
        };
        let rows = rows.collect::<Result<Vec<_>, _>>().ok()?;
        let mut messages: Vec<ConversationMessage> = Vec::new();
        for (role, source, created_ms, raw) in rows {
            let role = role.as_deref().unwrap_or_default();
            if role != "user" && role != "assistant" {
                continue;
            }
            let source = source.as_deref().unwrap_or_default();
            if !MESSAGE_SOURCES.contains(&source) {
                continue;
            }
            let SqlValue::Text(raw_text) = raw.unwrap_or(SqlValue::Null) else {
                continue;
            };
            let Ok(payload) = serde_json::from_str::<Value>(&raw_text) else {
                continue;
            };
            if payload.get("msg_type").and_then(Value::as_i64) != Some(1) {
                continue;
            }
            let Some(text) = payload
                .get("msg_content")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
            else {
                continue;
            };
            let timestamp = created_ms
                .as_ref()
                .map(sql_to_json)
                .and_then(|value| if value.is_number() { to_utc_iso(&value) } else { None });
            messages.push(ConversationMessage {
                role: role.to_string(),
                text: text.to_string(),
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
            executable: Some("mcode".to_string()),
            args: vec!["--session".to_string(), session.resume_ref.clone().unwrap_or_default()],
            workdir: session.workdir.clone(),
            reason: String::new(),
        }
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

    #[test]
    fn scans_sessions_and_reads_messages() {
        let home = tempfile::tempdir().unwrap();
        let adapter = MiniMaxCodeAdapter::new(home.path());
        let db = home.path().join(".minimax/v2/sqlite/runtime-state.sqlite");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let connection = Connection::open(&db).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE local_runtime_sessions (
                    session_id TEXT, workspace_dir TEXT, project_workspace_dir TEXT,
                    title TEXT, created_at_ms INTEGER, updated_at_ms INTEGER,
                    archived INTEGER, project_id TEXT, parent_session_id TEXT);
                CREATE TABLE local_runtime_projects (project_id TEXT, workspace_dir TEXT);
                CREATE TABLE local_runtime_turn_diffs (session_id TEXT, file_changes_json TEXT);
                CREATE TABLE local_runtime_message_rows (
                    id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, source TEXT,
                    created_at_ms INTEGER, data_json TEXT);
                INSERT INTO local_runtime_sessions VALUES
                    ('m1', '/home/u/mm', NULL, 'MM 会话', 1767225600000, 1767229200000, 0, 'p1', NULL),
                    ('m2', NULL, NULL, NULL, 1767225600000, 1767229300000, 0, 'p1', 'm1');
                INSERT INTO local_runtime_projects VALUES ('p1', '/home/u/mm-proj');
                INSERT INTO local_runtime_turn_diffs VALUES ('m1', '[{\"additions\": 5, \"deletions\": 2}, {}]');
                INSERT INTO local_runtime_message_rows VALUES
                    (1, 'm1', 'user', 'api', 1767225600000, '{\"msg_type\":1,\"msg_content\":\"跑测试\"}'),
                    (2, 'm1', 'assistant', 'api', 1767225601000, '{\"msg_type\":1,\"msg_content\":\"完成\"}'),
                    (3, 'm1', 'assistant', 'api', 1767225602000, '{\"msg_type\":2,\"msg_content\":\"中间态，跳过\"}'),
                    (4, 'm1', 'user', 'questionnaire', 1767225603000, '{\"msg_type\":1,\"msg_content\":\"噪声\"}');",
            )
            .unwrap();

        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.sessions.len(), 2);
        let m1 = result
            .sessions
            .iter()
            .find(|session| session.session_id == "m1")
            .unwrap();
        assert_eq!(m1.workdir, "/home/u/mm");
        assert_eq!(m1.title.as_deref(), Some("MM 会话"));
        assert_eq!(m1.additions, Some(5));
        assert_eq!(m1.deletions, Some(2));
        assert_eq!(m1.files_changed, Some(2));
        assert_eq!(m1.resume_kind, "cli");
        // 无 workspace 但有项目路径 → 回退 project_paths
        let m2 = result
            .sessions
            .iter()
            .find(|session| session.session_id == "m2")
            .unwrap();
        assert_eq!(m2.workdir, "/home/u/mm-proj");
        assert_eq!(m2.resume_kind, "none"); // parent_session_id 存在

        let content = adapter.read_messages(m1).unwrap();
        assert_eq!(content.messages.len(), 2); // mt2 与噪声源跳过
        assert_eq!(content.messages[0].text, "跑测试");
        assert_eq!(content.messages[1].text, "完成");
    }
}

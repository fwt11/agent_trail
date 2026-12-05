//! adapters/deepseek_harness.py 的 Rust 对应物（逐条对齐解析语义）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use serde_json::Value;

use crate::models::{ActivitySession, AdapterStatus, ResumePlan};
use super::jsonl_utils::{format_iso, fingerprint_paths, to_utc_iso};
use super::sqlite_utils::sql_to_json;
use super::{Adapter, ScanResult};

pub struct DeepSeekHarnessAdapter {
    home: PathBuf,
}

impl DeepSeekHarnessAdapter {
    pub fn new(home: &Path) -> Self {
        DeepSeekHarnessAdapter {
            home: home.to_path_buf(),
        }
    }

    fn index_path(&self) -> PathBuf {
        self.home.join(".dsh-tui/session-index.json")
    }

    fn database_path(&self) -> PathBuf {
        self.home.join(".dsh-tui/sessions.sqlite")
    }

    fn cache_path(&self) -> PathBuf {
        self.home
            .join(".dsh/storages/session_projcache/sessions")
    }
}

impl Adapter for DeepSeekHarnessAdapter {
    fn source(&self) -> &'static str {
        "deepseek-harness"
    }

    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        vec![
            (
                self.index_path()
                    .parent()
                    .unwrap_or(Path::new("/"))
                    .to_path_buf(),
                false,
            ),
            (self.cache_path(), false),
        ]
    }

    fn discover(&self) -> AdapterStatus {
        let available = self.index_path().is_file()
            || self.database_path().is_file()
            || self.cache_path().is_dir();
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
        let mut cache_paths: Vec<PathBuf> = Vec::new();
        if self.cache_path().is_dir() {
            if let Ok(reader) = std::fs::read_dir(self.cache_path()) {
                for entry in reader.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("json") {
                        cache_paths.push(path);
                    }
                }
            }
        }
        let mut fingerprint_inputs: Vec<PathBuf> = Vec::new();
        for path in [self.index_path(), self.database_path()] {
            if path.is_file() {
                fingerprint_inputs.push(path);
            }
        }
        fingerprint_inputs.extend(cache_paths.iter().cloned());
        let fingerprint = fingerprint_paths(&fingerprint_inputs, self.adapter_version())
            .ok_or_else(|| "fingerprint stat failed".to_string())?;
        if Some(fingerprint.as_str()) == previous_fingerprint {
            return Ok(ScanResult::unchanged(
                AdapterStatus {
                    source: self.source().to_string(),
                    kind: "ok".to_string(),
                    message: String::new(),
                    record_count: cache_paths.len() as u64,
                    error_count: 0,
                    last_scanned_at: None,
                },
                Some(fingerprint),
            ));
        }
        // index：entries（dict 或 list）→ {title, identity}
        let mut indexed: BTreeMap<String, (Option<String>, Option<Value>)> = BTreeMap::new();
        let mut error_count = 0usize;
        match std::fs::read_to_string(self.index_path()) {
            Ok(raw) => match serde_json::from_str::<Value>(&raw) {
                Ok(index) => {
                    let raw_entries = index.get("entries").cloned().unwrap_or(Value::Null);
                    let entries: Vec<(String, Value)> = match raw_entries {
                        Value::Object(object) => object
                            .into_iter()
                            .map(|(key, value)| (key, value))
                            .collect(),
                        Value::Array(items) => items
                            .into_iter()
                            .map(|item| {
                                let id = item
                                    .get("id")
                                    .or_else(|| item.get("sessionId"))
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string();
                                (id, item)
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    for (session_id, entry) in entries {
                        if session_id.is_empty() || !entry.is_object() {
                            error_count += 1;
                            continue;
                        }
                        let derived = entry.get("derived").and_then(Value::as_object);
                        let Some(derived) = derived else {
                            error_count += 1;
                            continue;
                        };
                        indexed.insert(
                            session_id,
                            (
                                derived.get("title").and_then(Value::as_str).map(String::from),
                                derived.get("identity").cloned(),
                            ),
                        );
                    }
                }
                Err(_) => error_count += 1,
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => error_count += 1,
        }
        // sessions.sqlite
        let mut database_records: BTreeMap<String, (Option<SqlValue>, Option<String>)> =
            BTreeMap::new();
        if self.database_path().is_file() {
            match super::sqlite_utils::open_readonly(&self.database_path()) {
                Ok(connection) => {
                    if let Ok(mut statement) = connection.prepare("SELECT id, created_at, cwd FROM sessions") {
                        if let Ok(rows) = statement.query_map([], |row| {
                            Ok((
                                row.get::<_, SqlValue>(0)?,
                                row.get::<_, Option<SqlValue>>(1)?,
                                row.get::<_, Option<String>>(2)?,
                            ))
                        }) {
                            for row in rows.flatten() {
                                let (id, created_at, cwd) = row;
                                let key = sql_to_json(&id).to_string().trim_matches('"').to_string();
                                database_records.insert(key, (created_at, cwd));
                            }
                        }
                    }
                }
                Err(_) => error_count += 1,
            }
        }
        // projcache JSON（文件名去掉 session- 前缀对齐 indexed/db id）
        let mut cache_records: BTreeMap<String, (Option<Value>, Option<String>)> = BTreeMap::new();
        let mut cache_files: BTreeMap<String, PathBuf> = BTreeMap::new();
        for path in &cache_paths {
            let Ok(raw) = std::fs::read_to_string(path) else {
                error_count += 1;
                continue;
            };
            let Ok(payload) = serde_json::from_str::<Value>(&raw) else {
                error_count += 1;
                continue;
            };
            let identity = payload
                .get("record")
                .and_then(|record| record.get("identity"))
                .and_then(Value::as_object);
            let Some(identity) = identity else {
                error_count += 1;
                continue;
            };
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            let normalized = stem.strip_prefix("session-").unwrap_or(&stem).to_string();
            let cache_id = if indexed.contains_key(&normalized)
                || database_records.contains_key(&normalized)
            {
                normalized
            } else {
                stem
            };
            let created_at = identity
                .get("createdAt")
                .filter(|value| !value.is_null())
                .cloned();
            let cwd = identity.get("cwd").and_then(Value::as_str).map(String::from);
            cache_records.insert(cache_id.clone(), (created_at, cwd));
            cache_files.insert(cache_id, path.clone());
        }
        let mut sessions: Vec<ActivitySession> = Vec::new();
        let mut session_ids: std::collections::BTreeSet<String> = indexed.keys().cloned().collect();
        session_ids.extend(database_records.keys().cloned());
        session_ids.extend(cache_records.keys().cloned());
        for session_id in session_ids {
            let index = indexed.get(&session_id);
            let database = database_records.get(&session_id);
            let cache = cache_records.get(&session_id);
            let workdir = database
                .and_then(|(_, cwd)| cwd.clone())
                .or_else(|| cache.as_ref().and_then(|(_, cwd)| cwd.clone()));
            let Some(workdir) = workdir.filter(|workdir| !workdir.is_empty()) else {
                error_count += 1;
                continue;
            };
            let raw_created = database
                .and_then(|(created, _)| created.clone())
                .filter(|value| !matches!(value, SqlValue::Null))
                .map(|value| sql_to_json(&value))
                .or_else(|| cache.as_ref().and_then(|(created, _)| created.clone()));
            let created_at = raw_created.as_ref().and_then(to_utc_iso);
            let source_path = cache_files
                .get(&session_id)
                .cloned()
                .unwrap_or_else(|| self.index_path());
            let updated_at = if source_path.is_file() {
                source_path
                    .symlink_metadata()
                    .ok()
                    .and_then(|metadata| metadata.modified().ok())
                    .map(chrono::DateTime::<chrono::Utc>::from)
                    .map(format_iso)
            } else {
                created_at.clone()
            };
            let Some(updated_at) = updated_at else {
                error_count += 1;
                continue;
            };
            let title = index.and_then(|(title, _)| title.clone());
            sessions.push(ActivitySession {
                    group_id: None,
                source: self.source().to_string(),
                session_id,
                workdir,
                title: title.clone(),
                title_source: if title.is_some() { "native" } else { "fallback" }.to_string(),
                created_at,
                updated_at,
                additions: None,
                deletions: None,
                files_changed: None,
                source_locator: source_path.to_string_lossy().into_owned(),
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

    fn resume_plan(&self, session: &ActivitySession) -> ResumePlan {
        ResumePlan {
            kind: "none".to_string(),
            workdir: session.workdir.clone(),
            executable: None,
            args: Vec::new(),
            reason: "DeepSeek Harness runtime and plugins are incompatible".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::fs;
    use std::io::Write;

    #[test]
    fn merges_index_database_and_cache() {
        let home = tempfile::tempdir().unwrap();
        let adapter = DeepSeekHarnessAdapter::new(home.path());
        // index
        let index = home.path().join(".dsh-tui/session-index.json");
        fs::create_dir_all(index.parent().unwrap()).unwrap();
        let mut file = fs::File::create(&index).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "entries": {
                    "d1": {"derived": {"title": "索引标题", "identity": {}}},
                    "d2": {"derived": {"title": "仅索引", "identity": {}}},
                }
            })
        )
        .unwrap();
        drop(file);
        // database
        let db = home.path().join(".dsh-tui/sessions.sqlite");
        let connection = Connection::open(&db).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE sessions (id TEXT, created_at TEXT, cwd TEXT);
                 INSERT INTO sessions VALUES ('d1', '2026-01-01T00:00:00Z', '/home/u/ds');
                 INSERT INTO sessions VALUES ('d3', '2026-01-02T00:00:00Z', '/home/u/ds3');",
            )
            .unwrap();
        // cache
        let cache = home
            .path()
            .join(".dsh/storages/session_projcache/sessions/session-d3.json");
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        fs::write(
            &cache,
            serde_json::json!({
                "record": {"identity": {"createdAt": "2026-01-02T01:00:00Z", "cwd": "/home/u/ds3"}}
            })
            .to_string(),
        )
        .unwrap();

        let result = adapter.scan(None, "now").unwrap();
        // d2 只有索引标题、无 db/cache workdir → 按 Python 语义跳过
        assert_eq!(result.sessions.len(), 2);
        assert!(result
            .sessions
            .iter()
            .all(|session| session.session_id != "d2"));
        let d1 = result
            .sessions
            .iter()
            .find(|session| session.session_id == "d1")
            .unwrap();
        assert_eq!(d1.title.as_deref(), Some("索引标题"));
        assert_eq!(d1.workdir, "/home/u/ds");
        assert_eq!(d1.source_locator, index.to_string_lossy());
        let d3 = result
            .sessions
            .iter()
            .find(|session| session.session_id == "d3")
            .unwrap();
        assert_eq!(d3.workdir, "/home/u/ds3");
        assert!(d3.source_locator.ends_with("session-d3.json"));
    }

    #[test]
    fn unavailable_without_sources() {
        let home = tempfile::tempdir().unwrap();
        let adapter = DeepSeekHarnessAdapter::new(home.path());
        let result = adapter.scan(None, "now").unwrap();
        assert_eq!(result.status.kind, "unavailable");
    }
}

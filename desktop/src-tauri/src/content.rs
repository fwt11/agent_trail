//! content.py 的 Rust 对应物：会话正文惰性索引器。
//!
//! 隐私边界与 Python 版一致：正文只进本机 index.sqlite 与控制台展示，
//! 源文件始终只读。

use std::path::Path;
use std::sync::Arc;

use crate::adapters::Adapter;
use crate::models::{ActivitySession, ConversationMessage, SessionFilter};
use crate::store::Store;

pub const MAX_MESSAGES_PER_SESSION: usize = 2000;
pub const MAX_CHARS_PER_MESSAGE: usize = 20000;
pub const MAX_SESSIONS_PER_CYCLE: usize = 50;

pub struct ContentIndexer {
    store: Arc<Store>,
    adapters: Vec<std::sync::Arc<dyn Adapter>>,
    pub max_sessions_per_cycle: usize,
    pub max_messages_per_session: usize,
    pub max_chars_per_message: usize,
}

impl ContentIndexer {
    pub fn new(
        store: Arc<Store>,
        adapters: Vec<std::sync::Arc<dyn Adapter>>,
    ) -> Self {
        ContentIndexer {
            store,
            adapters,
            max_sessions_per_cycle: MAX_SESSIONS_PER_CYCLE,
            max_messages_per_session: MAX_MESSAGES_PER_SESSION,
            max_chars_per_message: MAX_CHARS_PER_MESSAGE,
        }
    }

    /// 扫描后调用：把 locator 发生变化的会话正文增量索引，返回索引数。
    pub fn index_due(&self) -> usize {
        let mut indexed = 0usize;
        for adapter in &self.adapters {
            if indexed >= self.max_sessions_per_cycle {
                break;
            }
            if !adapter.supports_content() {
                continue;
            }
            let Ok(sessions) = self.store.list_sessions(&SessionFilter {
                sources: vec![adapter.source().to_string()],
                limit: 1_000_000,
                ..Default::default()
            }) else {
                continue;
            };
            for session in &sessions {
                if indexed >= self.max_sessions_per_cycle {
                    break;
                }
                if self.index_session(adapter.as_ref(), session) {
                    indexed += 1;
                }
            }
        }
        indexed
    }

    /// /api/session/messages：缓存新鲜直读，否则现读现索引。
    /// 返回 JSON payload（对齐 content.session_payload 的各 status 分支）。
    pub fn session_payload(
        &self,
        source: &str,
        session_id: &str,
    ) -> serde_json::Value {
        let Ok(Some(session)) = self.store.get_session(source, session_id) else {
            return serde_json::json!({ "status": "session_not_found" });
        };
        let Some(adapter) = self.adapters.iter().find(|a| a.source() == source) else {
            return serde_json::json!({ "status": "unsupported" });
        };
        if !adapter.supports_content() {
            return serde_json::json!({ "status": "unsupported" });
        }
        let stat = locator_stat(&session);
        let state = self.store.content_state(source, session_id).ok().flatten();
        if let Some((mtime_ns, size)) = stat {
            if self.is_fresh(&session, mtime_ns, size, adapter.adapter_version(), state.as_ref()) {
                let messages = self.store.list_messages(source, session_id).unwrap_or_default();
                return payload(&messages, state.map(|s| s.3).unwrap_or(false));
            }
            if let Some(content) = adapter.read_messages(&session) {
                let (messages, truncated) = self.truncate(content.messages);
                if self.write_index(adapter.as_ref(), &session, mtime_ns, size, &messages, truncated) {
                    return payload(&messages, truncated);
                }
                return serde_json::json!({ "status": "read_failed" });
            }
            return serde_json::json!({ "status": "read_failed" });
        }
        // 源文件已消失：只要缓存里还有正文就照常展示（墓碑语义）
        match state {
            None => serde_json::json!({ "status": "source_unavailable" }),
            Some(state) => {
                let messages = self.store.list_messages(source, session_id).unwrap_or_default();
                payload(&messages, state.3)
            }
        }
    }

    fn index_session(&self, adapter: &dyn Adapter, session: &ActivitySession) -> bool {
        let Some((mtime_ns, size)) = locator_stat(session) else {
            return false;
        };
        let state = self
            .store
            .content_state(&session.source, &session.session_id)
            .ok()
            .flatten();
        if self.is_fresh(session, mtime_ns, size, adapter.adapter_version(), state.as_ref()) {
            return false;
        }
        let Some(content) = adapter.read_messages(session) else {
            return false;
        };
        let (messages, truncated) = self.truncate(content.messages);
        self.write_index(adapter, session, mtime_ns, size, &messages, truncated)
    }

    fn write_index(
        &self,
        adapter: &dyn Adapter,
        session: &ActivitySession,
        mtime_ns: i64,
        size: i64,
        messages: &[ConversationMessage],
        truncated: bool,
    ) -> bool {
        self.store
            .index_content(
                &session.source,
                &session.session_id,
                &session.source_locator,
                mtime_ns,
                size,
                adapter.adapter_version(),
                messages,
                truncated,
                &crate::store::utc_now(),
            )
            .is_ok()
    }

    fn is_fresh(
        &self,
        session: &ActivitySession,
        mtime_ns: i64,
        size: i64,
        adapter_version: i64,
        state: Option<&(i64, i64, i64, bool)>,
    ) -> bool {
        let Some((old_mtime, old_size, old_version, _truncated)) = state else {
            return false;
        };
        mtime_ns == *old_mtime && size == *old_size && session.adapter_version == *old_version && adapter_version == session.adapter_version
    }

    fn truncate(
        &self,
        messages: Vec<ConversationMessage>,
    ) -> (Vec<ConversationMessage>, bool) {
        let truncated = messages.len() > self.max_messages_per_session;
        let mut capped: Vec<ConversationMessage> = Vec::new();
        for message in messages.into_iter().take(self.max_messages_per_session) {
            // Python 按字符数截断（len 是字符数）
            if message.text.chars().count() > self.max_chars_per_message {
                let mut text: String =
                    message.text.chars().take(self.max_chars_per_message).collect();
                text.push_str("…[truncated]");
                capped.push(ConversationMessage {
                    role: message.role,
                    text,
                    timestamp: message.timestamp,
                    kind: message.kind,
                });
            } else {
                capped.push(message);
            }
        }
        (capped, truncated)
    }
}

fn locator_stat(session: &ActivitySession) -> Option<(i64, i64)> {
    if session.source_locator.is_empty() {
        return None;
    }
    let metadata = Path::new(&session.source_locator).symlink_metadata().ok()?;
    let mtime_ns = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos() as i64;
    Some((mtime_ns, metadata.len() as i64))
}

fn payload(messages: &[ConversationMessage], truncated: bool) -> serde_json::Value {
    serde_json::json!({
        "status": "ok",
        "messages": messages.iter().map(|message| serde_json::json!({
            "role": message.role,
            "text": message.text,
            "timestamp": message.timestamp,
            "kind": message.kind,
        })).collect::<Vec<_>>(),
        "truncated": truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::ScanResult;
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};

    /// 单文件 transcript 假适配器（claude 布局）
    struct FakeContentAdapter {
        home: PathBuf,
    }

    impl FakeContentAdapter {
        fn new(home: &Path) -> Self {
            FakeContentAdapter {
                home: home.to_path_buf(),
            }
        }
    }

    impl Adapter for FakeContentAdapter {
        fn source(&self) -> &'static str {
            "fake-content"
        }
        fn supports_content(&self) -> bool {
            true
        }
        fn discover(&self) -> crate::models::AdapterStatus {
            AdapterStatusTest::ok(self.source())
        }
        fn scan(&self, _previous: Option<&str>, now: &str) -> Result<ScanResult, String> {
            let dir = self.home.join("data");
            let mut sessions = Vec::new();
            if dir.is_dir() {
                for entry in fs::read_dir(&dir).unwrap().flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                        sessions.push(crate::models::ActivitySession {
                    group_id: None,
                            source: self.source().to_string(),
                            session_id: path.file_stem().unwrap().to_string_lossy().into_owned(),
                            workdir: "/w".to_string(),
                            updated_at: now.to_string(),
                            workdir_normalized: "/w".to_string(),
                            title: None,
                            title_source: "missing".to_string(),
                            created_at: None,
                            additions: None,
                            deletions: None,
                            files_changed: None,
                            source_locator: path.to_string_lossy().into_owned(),
                            resume_kind: "none".to_string(),
                            resume_ref: None,
                            source_missing: false,
                            archived: false,
                            adapter_version: 1,
                            source_fingerprint: "fp".to_string(),
                            last_scanned_at: now.to_string(),
                        });
                    }
                }
            }
            Ok(ScanResult {
                status: AdapterStatusTest::ok(self.source()),
                fingerprint: Some("fp".to_string()),
                sessions,
                changed: true,
            })
        }
        fn read_messages(
            &self,
            session: &ActivitySession,
        ) -> Option<crate::models::ConversationContent> {
            let raw = fs::read_to_string(&session.source_locator).ok()?;
            let lines: Vec<crate::models::ConversationMessage> = raw
                .lines()
                .map(|line| crate::models::ConversationMessage {
                    role: "user".to_string(),
                    text: line.to_string(),
                    timestamp: None,
                    kind: "text".to_string(),
                })
                .collect();
            Some(crate::models::ConversationContent {
                messages: lines,
                truncated: false,
            })
        }
        fn resume_plan(&self, _session: &ActivitySession) -> crate::models::ResumePlan {
            unreachable!()
        }
    }

    // 小工具避免在测试里重复 AdapterStatus 字段
    struct AdapterStatusTest;
    impl AdapterStatusTest {
        fn ok(source: &str) -> crate::models::AdapterStatus {
            crate::models::AdapterStatus {
                source: source.to_string(),
                kind: "ok".to_string(),
                message: String::new(),
                record_count: 0,
                error_count: 0,
                last_scanned_at: None,
            }
        }
    }

    #[test]
    fn indexes_incrementally_and_reads_payload() {
        let home = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&home.path().join("i.sqlite")).unwrap());
        let adapter = FakeContentAdapter::new(home.path());
        let data = home.path().join("data");
        fs::create_dir_all(&data).unwrap();
        let transcript = data.join("s1.jsonl");
        let mut file = fs::File::create(&transcript).unwrap();
        writeln!(file, "第一条消息").unwrap();
        writeln!(file, "第二条消息").unwrap();
        drop(file);

        let adapters: Vec<std::sync::Arc<dyn Adapter>> =
            vec![std::sync::Arc::new(FakeContentAdapter::new(home.path()))];
        let indexer = ContentIndexer::new(store.clone(), adapters);

        // 先入库会话元数据
        let session = crate::models::ActivitySession {
                    group_id: None,
            source: "fake-content".to_string(),
            session_id: "s1".to_string(),
            workdir: "/w".to_string(),
            updated_at: "2026-01-01T00:00:00+00:00".to_string(),
            workdir_normalized: "/w".to_string(),
            title: None,
            title_source: "missing".to_string(),
            created_at: None,
            additions: None,
            deletions: None,
            files_changed: None,
            source_locator: transcript.to_string_lossy().into_owned(),
            resume_kind: "none".to_string(),
            resume_ref: None,
            source_missing: false,
            archived: false,
            adapter_version: 1,
            source_fingerprint: "fp".to_string(),
            last_scanned_at: String::new(),
        };
        store
            .replace_source("fake-content", &[session], Some("fp"), "t")
            .unwrap();

        assert_eq!(indexer.index_due(), 1);
        // 第二轮无变化
        assert_eq!(indexer.index_due(), 0);

        let payload = indexer.session_payload("fake-content", "s1");
        assert_eq!(payload["status"], "ok");
        assert_eq!(payload["messages"].as_array().unwrap().len(), 2);

        // 源文件消失：缓存仍可读
        fs::remove_file(&transcript).unwrap();
        let payload = indexer.session_payload("fake-content", "s1");
        assert_eq!(payload["status"], "ok");
        assert_eq!(payload["messages"].as_array().unwrap().len(), 2);

        // 未索引过的新会话 + 源消失 → source_unavailable
        let payload = indexer.session_payload("fake-content", "missing");
        assert_eq!(payload["status"], "session_not_found");
    }

    #[test]
    fn truncation_limits_applied() {
        let home = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&home.path().join("i.sqlite")).unwrap());
        let indexer = ContentIndexer::new(store, Vec::new());
        let messages: Vec<ConversationMessage> = (0..3000)
            .map(|_index| ConversationMessage {
                role: "user".to_string(),
                text: "x".repeat(21_000),
                timestamp: None,
                kind: "text".to_string(),
            })
            .collect();
        let (capped, truncated) = indexer.truncate(messages);
        assert!(truncated);
        assert_eq!(capped.len(), 2000);
        assert!(capped[0].text.ends_with("…[truncated]"));
        assert_eq!(capped[0].text.chars().count(), 20000 + "…[truncated]".chars().count());
    }
}

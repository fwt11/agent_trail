//! scanner.py 的 Rust 对应物：扫描调度（指纹去重、墓碑标记、周期循环）。
//!
//! scan_all 语义逐条对齐 scanner.py:24-79：
//! - ok/experimental 且 changed → replace_source；未变 → mark_unchanged
//! - unavailable → 有历史指纹则整 source 清空（墓碑），否则 mark_unchanged
//! - 其他 kind / 适配器异常 → mark_unchanged（异常状态记 kind=error）
//! - record_count 在 changed 时取 sessions.len()，否则取适配器自报值

use std::sync::Mutex;

use crate::adapters::{Adapter, ScanResult};
use crate::models::AdapterStatus;
use crate::store::Store;

pub struct ScanService {
    store: std::sync::Arc<Store>,
    adapters: Vec<std::sync::Arc<dyn Adapter>>,
    statuses: Mutex<Vec<AdapterStatus>>,
}

impl ScanService {
    pub fn new(
        store: std::sync::Arc<Store>,
        adapters: Vec<std::sync::Arc<dyn Adapter>>,
    ) -> Self {
        ScanService {
            store,
            adapters,
            statuses: Mutex::new(Vec::new()),
        }
    }

    /// statuses 按 source 排序返回（对齐 Python sorted(self._statuses)）
    pub fn statuses(&self) -> Vec<AdapterStatus> {
        let mut statuses = self.statuses.lock().unwrap().clone();
        statuses.sort_by(|a, b| a.source.cmp(&b.source));
        statuses
    }

    #[allow(dead_code)] // parity 脚本与后续统计使用
    pub fn adapters(&self) -> &[std::sync::Arc<dyn Adapter>] {
        &self.adapters
    }

    pub fn adapter(&self, source: &str) -> Option<std::sync::Arc<dyn Adapter>> {
        self.adapters
            .iter()
            .find(|adapter| adapter.source() == source)
            .cloned()
    }

    pub fn scan_all(&self) -> Result<Vec<AdapterStatus>, rusqlite::Error> {
        let now = crate::store::utc_now();
        let scanned_at = now.as_str();
        let mut statuses = Vec::new();
        for adapter in &self.adapters {
            let previous = self.store.get_fingerprint(adapter.source())?;
            let result: Result<ScanResult, String> =
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    adapter.scan(previous.as_deref(), scanned_at)
                })) {
                    Ok(result) => result,
                    Err(_) => Err("scan panicked".to_string()),
                };
            let status = match result {
                Ok(result) => {
                    let mut status = AdapterStatus {
                        source: adapter.source().to_string(),
                        kind: result.status.kind.clone(),
                        message: result.status.message.clone(),
                        record_count: if result.changed {
                            result.sessions.len() as u64
                        } else {
                            result.status.record_count
                        },
                        error_count: result.status.error_count,
                        last_scanned_at: Some(scanned_at.to_string()),
                    };
                    if status.kind == "ok" || status.kind == "experimental" {
                        if result.changed {
                            self.store.replace_source(
                                adapter.source(),
                                &result.sessions,
                                result.fingerprint.as_deref(),
                                scanned_at,
                            )?;
                        } else {
                            self.store.mark_unchanged(
                                adapter.source(),
                                previous.as_deref(),
                                scanned_at,
                            )?;
                        }
                        if !result.changed {
                            status.record_count = result.status.record_count;
                        }
                    } else if status.kind == "unavailable" {
                        if previous.is_some() {
                            self.store
                                .replace_source(adapter.source(), &[], None, scanned_at)?;
                        } else {
                            self.store
                                .mark_unchanged(adapter.source(), None, scanned_at)?;
                        }
                    } else {
                        self.store.mark_unchanged(
                            adapter.source(),
                            previous.as_deref(),
                            scanned_at,
                        )?;
                    }
                    status
                }
                Err(error) => {
                    self.store
                        .mark_unchanged(adapter.source(), previous.as_deref(), scanned_at)?;
                    AdapterStatus {
                        source: adapter.source().to_string(),
                        kind: "error".to_string(),
                        message: format!("scan failed: {error}"),
                        record_count: 0,
                        error_count: 0,
                        last_scanned_at: Some(scanned_at.to_string()),
                    }
                }
            };
            statuses.push(status);
        }
        *self.statuses.lock().unwrap() = statuses.clone();
        Ok(statuses)
    }
}

/// 后台扫描循环：interval 秒一轮；watcher 触发可提前唤醒（M1-4 接入）。
/// 存储级错误不终止调度（对齐 Python run_forever 的容错）。
#[allow(dead_code)]
pub fn run_forever(
    service: std::sync::Arc<ScanService>,
    interval_seconds: std::time::Duration,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || loop {
        let deadline = std::time::Instant::now() + interval_seconds;
        loop {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        let _ = service.scan_all();
    })
}

/// 供 serve 启动时的首次全量扫描。
#[allow(dead_code)]
pub fn initial_scan(service: &ScanService) -> Vec<AdapterStatus> {
    service.scan_all().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// 假适配器：可控的 scan 结果序列
    struct FakeAdapter {
        source: &'static str,
        root: PathBuf,
        results: Mutex<Vec<Result<ScanResult, String>>>,
    }

    impl FakeAdapter {
        fn new(source: &'static str, root: &Path) -> Self {
            FakeAdapter {
                source,
                root: root.to_path_buf(),
                results: Mutex::new(Vec::new()),
            }
        }

        fn push(&self, result: Result<ScanResult, String>) {
            self.results.lock().unwrap().push(result);
        }
    }

    fn ok_result(source: &str, ids: &[&str], fingerprint: &str, changed: bool) -> ScanResult {
        ScanResult {
            status: AdapterStatus {
                source: source.to_string(),
                kind: "ok".to_string(),
                message: String::new(),
                record_count: ids.len() as u64,
                error_count: 0,
                last_scanned_at: None,
            },
            fingerprint: Some(fingerprint.to_string()),
            sessions: ids
                .iter()
                .map(|id| crate::models::ActivitySession {
                    group_id: None,
                    source: source.to_string(),
                    session_id: id.to_string(),
                    workdir: "/w".to_string(),
                    updated_at: "2026-01-01T00:00:00+00:00".to_string(),
                    workdir_normalized: "/w".to_string(),
                    title: None,
                    title_source: "missing".to_string(),
                    created_at: None,
                    additions: None,
                    deletions: None,
                    files_changed: None,
                    source_locator: format!("/tmp/{id}.jsonl"),
                    resume_kind: "none".to_string(),
                    resume_ref: None,
                    source_missing: false,
                    archived: false,
                    adapter_version: 1,
                    source_fingerprint: fingerprint.to_string(),
                    last_scanned_at: String::new(),
                })
                .collect(),
            changed,
        }
    }

    impl Adapter for FakeAdapter {
        fn source(&self) -> &'static str {
            self.source
        }
        fn discover(&self) -> AdapterStatus {
            AdapterStatus {
                source: self.source.to_string(),
                kind: "ok".to_string(),
                message: String::new(),
                record_count: 0,
                error_count: 0,
                last_scanned_at: None,
            }
        }
        fn scan(&self, _previous: Option<&str>, _now: &str) -> Result<ScanResult, String> {
            // 按推送顺序消费（队列语义）
            let mut queue = self.results.lock().unwrap();
            if queue.is_empty() {
                return Ok(ok_result(self.source, &[], "stable", false));
            }
            queue.remove(0)
        }
        fn resume_plan(&self, _session: &crate::models::ActivitySession) -> crate::models::ResumePlan {
            crate::models::ResumePlan {
                kind: "none".to_string(),
                workdir: String::new(),
                executable: None,
                args: Vec::new(),
                reason: String::new(),
            }
        }
    }

    #[test]
    fn scan_all_replaces_tombstones_and_marks_errors() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Store::open(&dir.path().join("i.sqlite")).unwrap());
        let fake = FakeAdapter::new("fake-a", dir.path());
        fake.push(Ok(ok_result("fake-a", &["s1", "s2"], "fp1", true)));
        fake.push(Ok(ScanResult::unchanged(
            AdapterStatus {
                source: "fake-a".to_string(),
                kind: "ok".to_string(),
                message: String::new(),
                record_count: 2,
                error_count: 0,
                last_scanned_at: None,
            },
            Some("fp1".to_string()),
        )));
        fake.push(Ok(ok_result("fake-a", &["s2"], "fp2", true))); // s1 消失
        fake.push(Err("FileNotFoundError".to_string()));

        let service = std::sync::Arc::new(ScanService::new(store.clone(), vec![std::sync::Arc::new(fake) as std::sync::Arc<dyn Adapter>]));

        // 第一轮：全量入库
        let statuses = service.scan_all().unwrap();
        assert_eq!(statuses[0].kind, "ok");
        assert_eq!(statuses[0].record_count, 2);
        assert_eq!(store.session_count().unwrap(), 2);

        // 第二轮：指纹未变 → mark_unchanged，record_count 用适配器自报值
        let statuses = service.scan_all().unwrap();
        assert_eq!(statuses[0].record_count, 2);
        assert_eq!(store.session_count().unwrap(), 2);

        // 第三轮：s1 消失 → 墓碑
        service.scan_all().unwrap();
        let s1 = store.get_session("fake-a", "s1").unwrap().unwrap();
        assert!(s1.source_missing);
        let s2 = store.get_session("fake-a", "s2").unwrap().unwrap();
        assert!(!s2.source_missing);

        // 第四轮：适配器异常 → kind=error，库不再变化
        let statuses = service.scan_all().unwrap();
        assert_eq!(statuses[0].kind, "error");
        assert!(statuses[0].message.contains("FileNotFoundError"));
        assert_eq!(store.get_fingerprint("fake-a").unwrap().as_deref(), Some("fp2"));

        // statuses 按 source 排序
        assert!(service.statuses().iter().map(|s| s.source.as_str()).collect::<Vec<_>>().windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn unavailable_tombstones_only_with_history() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Store::open(&dir.path().join("i.sqlite")).unwrap());
        let fake = FakeAdapter::new("fake-b", dir.path());
        fake.push(Ok(ok_result("fake-b", &["s1"], "fp1", true)));
        fake.push(Ok(ScanResult {
            status: AdapterStatus {
                source: "fake-b".to_string(),
                kind: "unavailable".to_string(),
                message: String::new(),
                record_count: 0,
                error_count: 0,
                last_scanned_at: None,
            },
            fingerprint: None,
            sessions: Vec::new(),
            changed: true,
        }));
        let service = ScanService::new(store.clone(), vec![std::sync::Arc::new(fake) as std::sync::Arc<dyn Adapter>]);
        service.scan_all().unwrap();
        assert!(
            !store
                .get_session("fake-b", "s1")
                .unwrap()
                .unwrap()
                .source_missing
        );
        // 第二轮 unavailable：有历史指纹 → 整 source 墓碑（保留行，标记 missing）
        service.scan_all().unwrap();
        let session = store.get_session("fake-b", "s1").unwrap().unwrap();
        assert!(session.source_missing);
        assert_eq!(session.resume_kind, "none");
    }
}

//! 后端运行时组装：store + scanner + content indexer + watcher 的生命周期，
//! GUI 与无头 serve 共用同一套（对齐 cli.py serve 的编排）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::adapters::{default_adapters, Adapter};
use crate::content::ContentIndexer;
use crate::scanner::ScanService;
use crate::store::Store;
use crate::watch::SourceWatcher;

/// watcher 健康时安全网轮询的周期（对齐 cli.py: max(interval, 300s)）
#[allow(dead_code)] // 被 settings.scan_interval_secs 取代，保留文档价值
const WATCHER_SAFETY_INTERVAL: Duration = Duration::from_secs(300);
/// watcher 不可用时的轮询周期
const POLL_INTERVAL: Duration = Duration::from_secs(30);

pub struct Runtime {
    pub store: Arc<Store>,
    pub scanner: Arc<ScanService>,
    pub indexer: Arc<ContentIndexer>,
    pub chat: Option<Arc<crate::chat::manager::ChatManager>>,
    pub data_dir: Option<PathBuf>,
    pub content_enabled: bool,
    #[allow(dead_code)] // api.rs status 端点读取
    pub chat_enabled: bool,
    stop: Arc<AtomicBool>,
}

impl Runtime {
    /// 组装并执行一次全量扫描 + 增量索引。
    ///
    /// * `home`     —— 各 agent 数据的根（默认用户主目录）
    /// * `data_dir` —— 索引库目录（默认 ~/.session-trail）
    /// * `watch`    —— 是否启用 inotify watcher
    /// * `content`  —— 是否启用正文索引（--no-content-index 对应 false）
    /// * `memory`   —— 是否启用项目记忆三件套（--no-memory / SESSION_TRAIL_NO_MEMORY 对应 false）
    pub fn start(home: &Path, data_dir: &Path, watch: bool, content: bool, memory: bool) -> Result<Self, String> {
        let store = Arc::new(
            Store::open(&data_dir.join("index.sqlite"))
                .map_err(|error| format!("open store: {error}"))?,
        );
        let adapters: Vec<Arc<dyn Adapter>> = default_adapters(home);
        // watcher 只需要各 adapter 的 watch_roots，先取出来
        let roots: Vec<(PathBuf, bool)> = adapters
            .iter()
            .flat_map(|adapter| adapter.watch_roots())
            .collect();
        let scanner = Arc::new(ScanService::new(store.clone(), adapters.clone()));
        let indexer = Arc::new(ContentIndexer::new(store.clone(), adapters));
        // chat 独立于正文索引（Python：--no-content-index 时 chat still works）；
        // 项目记忆由 --no-memory / SESSION_TRAIL_NO_MEMORY 单独关闭。
        let memory_enabled = memory && !env_flag("SESSION_TRAIL_NO_MEMORY");
        let chat = Some(crate::chat::manager::ChatManager::new(
            store.clone(),
            Some(data_dir.join("chat_uploads")),
            memory_enabled,
            true,
        ));
        // 审批待处理 → 桌面通知（侧栏徽标太隐蔽，2026-12-08 教训）
        if let Some(chat) = chat.as_ref() {
            chat.set_approval_notify_hook(std::sync::Arc::new(|thread_title, approval_title| {
                let thread_title = thread_title.to_string();
                let approval_title = approval_title.to_string();
                tokio::spawn(async move {
                    let _ = crate::notify::send_approval(&thread_title, &approval_title).await;
                });
            }));
        }
        let runtime = Runtime {
            store,
            scanner,
            indexer,
            chat,
            data_dir: Some(data_dir.to_path_buf()),
            content_enabled: content,
            chat_enabled: true,
            stop: Arc::new(AtomicBool::new(false)),
        };
        runtime.initial_pass();
        if watch {
            runtime.start_watch_loop(roots, watch_source());
        }
        Ok(runtime)
    }

    fn initial_pass(&self) {
        let _ = self.scanner.scan_all();
        if self.content_enabled {
            let _ = self.indexer.index_due();
        }
    }

    /// 扫描主循环：watcher 事件唤醒（去抖 + burst 间隔）或安全网轮询。
    fn start_watch_loop(&self, roots: Vec<(PathBuf, bool)>, watcher_name: &'static str) {
        let stop = self.stop.clone();
        let scanner = self.scanner.clone();
        let indexer = self.indexer.clone();
        let content_enabled = self.content_enabled;
        let data_dir = self.data_dir.clone();
        let _ = std::thread::Builder::new()
            .name(watcher_name.to_string())
            .spawn(move || {
                let mut watcher = match SourceWatcher::new(roots) {
                    Ok(watcher) => Some(watcher),
                    Err(_) => None,
                };
                loop {
                    // 安全网轮询周期可由设置调整（scan_interval_secs，60-3600，默认 300；
                    // watcher 不可用时的 30s 快轮询不受设置影响）
                    let interval = match &watcher {
                        Some(_) => Duration::from_secs(crate::settings::scan_interval_secs(
                            data_dir.as_deref(),
                        )),
                        None => POLL_INTERVAL,
                    };
                    let woken_by_watch = match &watcher {
                        Some(watcher) => watcher.wait_triggered(interval),
                        None => {
                            if wait_or_stop(&stop, interval) {
                                return;
                            }
                            false
                        }
                    };
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    if woken_by_watch {
                        if let Some(watcher) = watcher.as_mut() {
                            watcher.resync();
                        }
                    }
                    let _ = scanner.scan_all();
                    if content_enabled {
                        let _ = indexer.index_due();
                    }
                }
            })
            .expect("spawn scan loop");
    }

    /// 手动「立即刷新」（/api/refresh 与托盘菜单）：同步扫描 + 索引。
    pub fn refresh(&self) {
        let _ = self.scanner.scan_all();
        if self.content_enabled {
            let _ = self.indexer.index_due();
        }
    }

    /// 停止后台循环（进程退出时无需显式调用；测试用）。
    #[allow(dead_code)]
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(chat) = &self.chat {
            let chat = chat.clone();
            tokio::spawn(async move {
                chat.close_all().await;
            });
        }
    }
}

fn watch_source() -> &'static str {
    "scan-loop"
}

/// Python `_env_flag` 语义：值 trim + 小写后 ∈ {1, true, yes, on} 视为开。
pub(crate) fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|value| {
            matches!(
                value.trim().to_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// 分段睡眠等待，stop 置位时立即返回 true（AtomicBool 无时长 wait）。
fn wait_or_stop(stop: &Arc<AtomicBool>, duration: Duration) -> bool {
    let deadline = std::time::Instant::now() + duration;
    loop {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200).min(deadline - now));
    }
}

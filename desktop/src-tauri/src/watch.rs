//! watcher.py 的 Rust 对应物：notify（inotify 后端）+ 手工去抖。
//!
//! 语义对齐（watcher.py:43-54, 166-193）：
//! - 事件掩码不含「写中间态」（notify 的 Modify(Data) ≈ IN_MODIFY）：
//!   只认 Create/Remove/重命名/Metadata/CloseWrite，避免写到一半触发
//! - 去抖窗口 1s + burst 内最小间隔 5s（防饿死）
//! - watcher 只负责「唤醒 scan_all」；指纹去重使误触发退化为 no-op
//! - 根目录不存在时 watch 最近存在的祖先（通知可能晚于目录创建到达）

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, EventKind, ModifyKind};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};

/// 去抖：事件后至少静默 1s 才触发
const DEBOUNCE: Duration = Duration::from_secs(1);
/// burst 内两次触发最小间隔 5s
const MIN_BURST_GAP: Duration = Duration::from_secs(5);

pub struct SourceWatcher {
    watcher: RecommendedWatcher,
    events: Receiver<()>,
    roots: Vec<(PathBuf, bool)>,
    pub healthy: bool,
    last_triggered: std::sync::Mutex<Option<Instant>>,
}

impl SourceWatcher {
    /// roots: (path, recursive)；路径不存在时向上找最近存在的祖先挂 watch。
    pub fn new(roots: Vec<(PathBuf, bool)>) -> notify::Result<Self> {
        let (tx, events) = std::sync::mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else { return };
            if is_relevant(&event) {
                let _ = tx.send(());
            }
        })?;
        let mut healthy = true;
        for (path, recursive) in &roots {
            let watch_path = nearest_existing_ancestor(path);
            let mode = if *recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            if watcher.watch(&watch_path, mode).is_err() {
                healthy = false;
            }
        }
        Ok(SourceWatcher {
            watcher,
            events,
            roots,
            healthy,
            last_triggered: std::sync::Mutex::new(None),
        })
    }

    /// 扫描后重挂 watch（新建目录/根被重建的自愈）。
    pub fn resync(&mut self) {
        for (path, recursive) in &self.roots {
            let watch_path = nearest_existing_ancestor(path);
            let mode = if *recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            let _ = self.watcher.unwatch(&watch_path);
            if self.watcher.watch(&watch_path, mode).is_err() {
                self.healthy = false;
            }
        }
    }

    /// 阻塞等待下一次「应扫描」信号：watcher 事件（去抖后）或 interval 超时。
    /// 返回 true 表示由 watcher 事件唤醒。
    pub fn wait_triggered(&self, interval: Duration) -> bool {
        let deadline = Instant::now() + interval;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let timeout = deadline - now;
            match self.events.recv_timeout(timeout.min(DEBOUNCE)) {
                Ok(()) => {
                    // 去抖：再等 1s 静默窗口，期间的事件合并为一次触发
                    let mut quiet_deadline = Instant::now() + DEBOUNCE;
                    loop {
                        let remain = quiet_deadline.saturating_duration_since(Instant::now());
                        if remain.is_zero() {
                            break;
                        }
                        match self.events.recv_timeout(remain) {
                            Ok(()) => {
                                quiet_deadline = Instant::now() + DEBOUNCE;
                                continue;
                            }
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => return false,
                        }
                    }
                    // burst 间隔保护：距上次实际触发不足 5s，补足间隔再触发
                    {
                        let mut last = self.last_triggered.lock().unwrap();
                        if let Some(triggered_at) = *last {
                            let gap = Instant::now().saturating_duration_since(triggered_at);
                            if gap < MIN_BURST_GAP {
                                let _ = self.events.recv_timeout(MIN_BURST_GAP - gap);
                            }
                        }
                        *last = Some(Instant::now());
                    }
                    return true;
                }
                Err(RecvTimeoutError::Timeout) => return false,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }
}

/// 事件掩码对齐 Python 版：跳过写中间态（Data 变更），其余触发。
fn is_relevant(event: &notify::Event) -> bool {
    match &event.kind {
        EventKind::Create(CreateKind::Any | CreateKind::Folder | CreateKind::File | CreateKind::Other) => true,
        EventKind::Modify(ModifyKind::Metadata(_) | ModifyKind::Name(_) | ModifyKind::Any | ModifyKind::Other) => true,
        EventKind::Modify(ModifyKind::Data(DataChange::Any | DataChange::Other)) => {
            // IN_MODIFY 写中间态：跳过；CLOSE_WRITE 由 Access 分支单独触发
            false
        }
        EventKind::Modify(_) => true,
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Remove(_) => true,
        _ => false,
    }
}

fn nearest_existing_ancestor(path: &Path) -> PathBuf {
    let mut candidate = path.to_path_buf();
    loop {
        if candidate.exists() {
            return candidate;
        }
        match candidate.parent() {
            Some(parent) => candidate = parent.to_path_buf(),
            None => return candidate,
        }
    }
}

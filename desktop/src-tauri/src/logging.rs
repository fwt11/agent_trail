//! 轻量文件日志（零新依赖）：追加写 `<data_dir>/desktop.log`，超过 1MB 轮转为 `.log.1`。
//!
//! 目的：GUI 用户的后端可观测性——此前启动失败、扫描异常只有 eprintln，
//! 「点了没窗口」时无从排查（0.2.4-0.2.6 的 dpkg 锁教训同源：失败要留痕）。
//! `--verbose`（serve）或 `SESSION_TRAIL_VERBOSE=1`（GUI）时镜像到 stderr。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const LOG_FILE: &str = "desktop.log";
const LOG_MAX_BYTES: u64 = 1_000_000;

static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static VERBOSE: AtomicBool = AtomicBool::new(false);

/// 初始化日志路径与 verbose 镜像；失败静默（日志不可用不影响主功能）。
/// data_dir 为 None 时回退 `~/.session-trail/`。
pub fn init(data_dir: Option<&Path>, verbose: bool) {
    VERBOSE.store(verbose, Ordering::Relaxed);
    let base = data_dir
        .map(|path| path.to_path_buf())
        .or_else(|| dirs::home_dir().map(|home| home.join(".session-trail")))
        .unwrap_or_else(|| PathBuf::from("."));
    let path = base.join(LOG_FILE);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut guard) = LOG_PATH.lock() {
        *guard = Some(path);
    }
}

/// 追加一行 `[UTC时间] [级别] 消息`；verbose 时镜像 stderr
pub fn log(level: &str, message: &str) {
    if VERBOSE.load(Ordering::Relaxed) {
        eprintln!("[{level}] {message}");
    }
    let Ok(guard) = LOG_PATH.lock() else { return };
    let Some(path) = guard.as_ref() else { return };
    if let Ok(metadata) = fs::metadata(path) {
        if metadata.len() > LOG_MAX_BYTES {
            let rotated = path.with_extension("log.1");
            let _ = fs::rename(path, &rotated);
        }
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let _ = writeln!(file, "[{}] [{}] {}", crate::store::utc_now(), level, message);
}

pub fn info(message: &str) {
    log("info", message);
}

pub fn warn(message: &str) {
    log("warn", message);
}

pub fn error(message: &str) {
    log("error", message);
}

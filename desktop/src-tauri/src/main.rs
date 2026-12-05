//! session-trail 桌面版（Tauri 壳 + 内嵌 Rust 后端）。
//!
//! 默认启动 GUI：内嵌 axum 起同形 HTTP API，窗口加载带 key 的回环 URL，
//! 前端（Python 版 static/ 同步而来）零改动复用。
//! `serve` 为无头模式：同一后端不打开窗口，供测试 / parity 对比。

mod adapters;
mod app;
mod chat;
mod content;
mod handoff;
mod launcher;
mod models;
mod pathenv;
mod project_memory;
mod quota;
mod runtime;
mod scanner;
mod server;
mod skills;
mod store;
mod tray_sni;
mod watch;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "session-trail-desktop",
    version,
    about = "Agent 足迹桌面版（Rust + Tauri）"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// 无头模式：内嵌后端 + HTTP API（不打开窗口，供测试/parity）
    Serve {
        /// 监听端口（0 = 随机）
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// 各 agent 数据的根目录（默认用户主目录）
        #[arg(long)]
        home: Option<String>,
        /// 索引库目录（默认 ~/.session-trail）
        #[arg(long)]
        data_dir: Option<String>,
        /// 禁用 inotify watcher（退化为 30s 轮询）
        #[arg(long, default_value_t = false)]
        no_watch: bool,
        /// 禁用正文索引（隐私模式：应用内搜索与会话消息视图关闭，chat 仍可用）
        #[arg(long, default_value_t = false)]
        no_content_index: bool,
        /// 禁用项目记忆三件套（PROJECT/DECISIONS/TASKS.md；交接不再初始化与更新）
        #[arg(long, default_value_t = false)]
        no_memory: bool,
    },
    /// 一次性扫描各适配器并打印状态（JSONL，对齐 Python `scan`）
    Scan {
        /// 各 agent 数据的根目录（默认用户主目录）
        #[arg(long)]
        home: Option<String>,
        /// 索引库目录（默认 ~/.session-trail）
        #[arg(long)]
        data_dir: Option<String>,
    },
    /// 列出已索引会话（JSONL，逐行一个会话，对齐 Python `list`）
    List {
        /// 各 agent 数据的根目录（默认用户主目录）
        #[arg(long)]
        home: Option<String>,
        /// 索引库目录（默认 ~/.session-trail）
        #[arg(long)]
        data_dir: Option<String>,
    },
    /// 打印版本号
    Version,
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Serve {
            port,
            home,
            data_dir,
            no_watch,
            no_content_index,
            no_memory,
        }) => {
            let code =
                server::serve_headless(port, home, data_dir, no_watch, no_content_index, no_memory);
            std::process::exit(code);
        }
        Some(Command::Scan { home, data_dir }) => {
            std::process::exit(run_scan(home, data_dir));
        }
        Some(Command::List { home, data_dir }) => {
            std::process::exit(run_list(home, data_dir));
        }
        Some(Command::Version) => println!("session-trail-desktop {}", env!("CARGO_PKG_VERSION")),
        None => app::run_gui(),
    }
}

/// home/data_dir 默认值解析（serve 与 scan/list 共用的约定）
fn resolve_dirs(
    home: Option<String>,
    data_dir: Option<String>,
) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let home = match home {
        Some(path) => std::path::PathBuf::from(path),
        None => dirs::home_dir().ok_or("cannot resolve home directory")?,
    };
    let data_dir = match data_dir {
        Some(path) => std::path::PathBuf::from(path),
        None => home.join(".session-trail"),
    };
    Ok((home, data_dir))
}

/// `scan`：一次性扫描并逐行打印 AdapterStatus JSON + scan_complete 汇总行。
fn run_scan(home: Option<String>, data_dir: Option<String>) -> i32 {
    crate::pathenv::augment_process_path(&[]);
    let (home, data_dir) = match resolve_dirs(home, data_dir) {
        Ok(dirs) => dirs,
        Err(error) => {
            eprintln!("[scan] {error}");
            return 1;
        }
    };
    let store = match crate::store::Store::open(&data_dir.join("index.sqlite")) {
        Ok(store) => std::sync::Arc::new(store),
        Err(error) => {
            eprintln!("[scan] open store: {error}");
            return 1;
        }
    };
    let adapters = crate::adapters::default_adapters(&home);
    let scanner = crate::scanner::ScanService::new(store, adapters);
    let started = std::time::Instant::now();
    let statuses = match scanner.scan_all() {
        Ok(statuses) => statuses,
        Err(error) => {
            eprintln!("[scan] {error}");
            return 1;
        }
    };
    for status in &statuses {
        match serde_json::to_string(status) {
            Ok(line) => println!("{line}"),
            Err(error) => {
                eprintln!("[scan] serialize status: {error}");
                return 1;
            }
        }
    }
    let elapsed_ms = (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
    let summary = serde_json::json!({
        "event": "scan_complete",
        "adapter_count": statuses.len(),
        "elapsed_ms": elapsed_ms,
    });
    println!("{summary}");
    0
}

/// `list`：逐行打印已索引会话 JSON（与 /api/sessions 同字段）。
fn run_list(home: Option<String>, data_dir: Option<String>) -> i32 {
    crate::pathenv::augment_process_path(&[]);
    // list 只读索引库；--home 仅为 CLI 形状对齐保留
    let (_home, data_dir) = match resolve_dirs(home, data_dir) {
        Ok(dirs) => dirs,
        Err(error) => {
            eprintln!("[list] {error}");
            return 1;
        }
    };
    let store = match crate::store::Store::open(&data_dir.join("index.sqlite")) {
        Ok(store) => store,
        Err(error) => {
            eprintln!("[list] open store: {error}");
            return 1;
        }
    };
    let sessions = match store.list_sessions(&crate::models::SessionFilter::default()) {
        Ok(sessions) => sessions,
        Err(error) => {
            eprintln!("[list] {error}");
            return 1;
        }
    };
    for session in &sessions {
        match serde_json::to_string(session) {
            Ok(line) => println!("{line}"),
            Err(error) => {
                eprintln!("[list] serialize session: {error}");
                return 1;
            }
        }
    }
    0
}

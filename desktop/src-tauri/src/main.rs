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
        Some(Command::Version) => println!("session-trail-desktop {}", env!("CARGO_PKG_VERSION")),
        None => app::run_gui(),
    }
}

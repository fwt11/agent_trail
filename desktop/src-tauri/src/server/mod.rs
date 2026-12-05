//! 内嵌 HTTP 后端：同形复刻 Python 版 server.py 的 API 面（M1 子集）。
//!
//! 鉴权语义逐条对齐 server.py:879-887：
//! - Host 头必须精确等于 `127.0.0.1:{port}`（防 DNS rebinding）
//! - `/api/*` GET 需 `X-Session-Trail-Key` 头（恒时比较）
//! - `/api/*` POST 额外要求 `Origin == base_url`
//!
//! key 每次启动随机生成，入口 URL 形如 `http://127.0.0.1:{port}/?key=...`，
//! 与 Python 版契约一致（前端从 URL 读 key 后写 sessionStorage 并抹掉）。

pub mod api;
pub mod auth;
pub mod chat_api;
pub mod embed;

/// chat send 的 prompt 上限（Python CHAT_BODY_MAX）
pub const CHAT_BODY_MAX: usize = 64 * 1024;

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;
use rand::Rng;

use crate::runtime::Runtime;

#[derive(Clone)]
pub struct AppState {
    pub key: String,
    pub base_url: String,
    /// Host 头的精确期望值（`127.0.0.1:{port}`）
    pub host_header: String,
    pub runtime: Arc<Runtime>,
}

pub type SharedState = Arc<AppState>;

/// 启动内嵌后端，返回带 key 的入口 URL。`port=0` 绑定随机端口。
pub async fn start_server(port: u16, runtime: Arc<Runtime>) -> Result<String, String> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|error| format!("bind 127.0.0.1:{port}: {error}"))?;
    let bound = listener.local_addr().map_err(|error| error.to_string())?;
    let port = bound.port();
    let key = generate_key();
    let base_url = format!("http://127.0.0.1:{port}");
    let state: SharedState = Arc::new(AppState {
        key: key.clone(),
        host_header: format!("127.0.0.1:{port}"),
        base_url: base_url.clone(),
        runtime: runtime.clone(),
    });
    // 聊天后台任务（空闲回收 + 配置预取）在 tokio 上下文内启动
    if let Some(chat) = runtime.chat.as_ref() {
        chat.start_background();
    }
    let router = router(state);
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            eprintln!("[server] {error}");
        }
    });
    Ok(format!("{base_url}/?key={key}"))
}

/// 无头模式入口（`serve` 子命令）：不建窗口，stdout 打印入口 URL（与
/// Python `serve` 的 stdout 契约一致），Ctrl-C 退出。
pub fn serve_headless(
    port: u16,
    home: Option<String>,
    data_dir: Option<String>,
    no_watch: bool,
    no_content_index: bool,
    no_memory: bool,
) -> i32 {
    let runtime = match build_runtime(home, data_dir, !no_watch, !no_content_index, !no_memory) {
        Ok(runtime) => Arc::new(runtime),
        Err(error) => {
            eprintln!("[runtime] {error}");
            return 1;
        }
    };
    // serve 启动时后台强制刷新一次更新检查（绕过一天缓存），失败静默
    if let Some(data_dir) = runtime.data_dir.clone() {
        crate::update::refresh_update_cache_background(data_dir);
    }
    let runtime_for_server = runtime.clone();
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    let code = runtime.block_on(async move {
        match start_server(port, runtime_for_server).await {
            Ok(url) => {
                println!("{url}");
                // 保持进程运行直到 Ctrl-C（扫描循环是独立线程）
                let _ = tokio::signal::ctrl_c().await;
                0
            }
            Err(error) => {
                eprintln!("[server] {error}");
                1
            }
        }
    });
    code
}

/// 组装后端运行时（GUI 与 serve 共用）。
pub fn build_runtime(
    home: Option<String>,
    data_dir: Option<String>,
    watch: bool,
    content: bool,
    memory: bool,
) -> Result<Runtime, String> {
    // 桌面启动 PATH 补全（serve 子进程与探测共享，对齐 cli.main）
    crate::pathenv::augment_process_path(&[]);
    let home = match home {
        Some(path) => std::path::PathBuf::from(path),
        None => dirs::home_dir().ok_or("cannot resolve home directory")?,
    };
    let data_dir = match data_dir {
        Some(path) => std::path::PathBuf::from(path),
        None => home.join(".session-trail"),
    };
    Runtime::start(&home, &data_dir, watch, content, memory)
}

fn router(state: SharedState) -> Router {
    Router::new()
        .route("/api/chat/capabilities", get(chat_api::chat_capabilities_real))
        .route("/api/chat/threads", get(chat_api::chat_threads))
        .route("/api/chat/thread", get(chat_api::chat_thread))
        .route("/api/chat/new", post(chat_api::chat_new))
        .route("/api/chat/send", post(chat_api::chat_send).layer(axum::extract::DefaultBodyLimit::max(15 * 1024 * 1024)))
        .route("/api/chat/cancel", post(chat_api::chat_cancel))
        .route("/api/chat/stream", get(chat_api::chat_stream))
        .route("/api/chat/config", get(chat_api::chat_config))
        .route("/api/chat/config-defaults", get(chat_api::chat_config_defaults))
        .route("/api/chat/config-refresh", get(chat_api::chat_config_refresh))
        .route("/api/chat/approvals", get(chat_api::chat_approvals))
        .route("/api/chat/approvals/decision", post(chat_api::chat_approval_decision))
        .route("/api/chat/agent", post(chat_api::chat_agent))
        .route("/api/chat/settings", post(chat_api::chat_settings))
        .route("/api/chat/messages/delete", post(chat_api::chat_messages_delete))
        .route("/api/chat/file", get(chat_api::chat_file))
        .route("/api/chat/handoff", post(chat_api::chat_handoff))
        .route("/api/chat/overlay", post(chat_api::chat_overlay))
        .route("/api/chat/overlay/refresh", post(chat_api::chat_overlay_refresh))
        .route("/api/quota", get(chat_api::quota))
        .route("/api/status", get(api::status))
        .route("/api/sessions", get(api::sessions))
        .route("/api/session/messages", get(api::session_messages))
        .route("/api/search", get(api::search))
        .route("/api/workdir/sessions", get(api::workdir_sessions))
        .route("/api/skills", get(api::skills_scan))
        .route("/api/fs/list", get(api::fs_list))
        .route("/api/refresh", post(api::refresh))
        .route("/api/resume", post(api::resume))
        .route("/api/skills/install", post(api::skills_install))
        .route("/api/skills/remove", post(api::skills_remove))
        .route("/api/update/check", post(api::update_check))
        .route("/api/update/status", get(api::update_status))
        .route("/", get(embed::index))
        .route("/styles.css", get(embed::styles_css))
        .route("/app.js", get(embed::app_js))
        .route("/i18n.js", get(embed::i18n_js))
        .route("/logos/{source}", get(embed::logo))
        // Python 版对 send 以外的 POST 统一 64KB 上限
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::guard,
        ))
        .with_state(state)
}

/// `secrets.token_urlsafe(32)` 等价：32 随机字节 → base64url（无填充）。
fn generate_key() -> String {
    use base64::Engine as _;
    let mut bytes = [0u8; 32];
    rand::rng().fill(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn send_raw(port: u16, request: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        stream.write_all(request.as_bytes()).await.expect("write");
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.expect("read");
        String::from_utf8_lossy(&buf).into_owned()
    }

    #[tokio::test]
    async fn auth_403_matrix_and_static_headers() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let runtime = Arc::new(
            Runtime::start(home.path(), data.path(), false, true, true).expect("start runtime"),
        );
        let url = start_server(0, runtime).await.expect("start server");
        let (base, key) = url.split_once("/?key=").expect("url has key");
        let port: u16 = base
            .rsplit_once(':')
            .expect("port")
            .1
            .parse()
            .expect("u16");
        let host = format!("127.0.0.1:{port}");

        // 1) 无 key → 403
        let resp = send_raw(
            port,
            &format!("GET /api/status HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");

        // 2) 错 key → 403
        let resp = send_raw(
            port,
            &format!(
                "GET /api/status HTTP/1.1\r\nHost: {host}\r\nX-Session-Trail-Key: wrong\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");

        // 3) 坏 Host（DNS rebinding）→ 403
        let resp = send_raw(
            port,
            &format!(
                "GET /api/status HTTP/1.1\r\nHost: evil.example:{port}\r\nX-Session-Trail-Key: {key}\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");

        // 4) 合法 GET → 200 + chat_enabled=false
        let resp = send_raw(
            port,
            &format!(
                "GET /api/status HTTP/1.1\r\nHost: {host}\r\nX-Session-Trail-Key: {key}\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert!(resp.contains("\"chat_enabled\":true"), "{resp}");

        // 5) POST 缺 Origin → 403
        let resp = send_raw(
            port,
            &format!(
                "POST /api/refresh HTTP/1.1\r\nHost: {host}\r\nX-Session-Trail-Key: {key}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");

        // 6) POST 合法 Origin + key → 200
        let resp = send_raw(
            port,
            &format!(
                "POST /api/refresh HTTP/1.1\r\nHost: {host}\r\nOrigin: {base}\r\nX-Session-Trail-Key: {key}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");

        // 7) 静态页带安全响应头，logo 非白名单路径 404
        let resp = send_raw(
            port,
            &format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert!(resp.to_lowercase().contains("content-security-policy:"), "{resp}");

        let resp = send_raw(
            port,
            &format!(
                "GET /logos/..%2Findex.html HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 404"), "{resp}");
    }
}

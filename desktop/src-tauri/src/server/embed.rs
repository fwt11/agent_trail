//! 静态资源：rust-embed 内嵌 ui/（build.rs 从 Python 版 static/ 同步），
//! 白名单路由 + 安全响应头逐条对齐 server.py 的 _respond/_static/_logo。

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "ui/"]
struct Ui;

/// 各 agent 官方图标白名单（防穿越；对齐 server.LOGO_FILES）
const LOGO_FILES: &[(&str, &str)] = &[
    ("codebuddy", "codebuddy.png"),
    ("zcode", "zcode.png"),
    ("minimax-code", "minimax-code.png"),
    ("kimi-code", "kimi-code.ico"),
    ("opencode", "opencode.ico"),
];

pub async fn index() -> Response {
    serve_file("index.html", "text/html; charset=utf-8", false)
}

pub async fn styles_css() -> Response {
    serve_file("styles.css", "text/css; charset=utf-8", false)
}

pub async fn app_js() -> Response {
    serve_file("app.js", "application/javascript; charset=utf-8", false)
}

pub async fn i18n_js() -> Response {
    serve_file("i18n.js", "application/javascript; charset=utf-8", false)
}

pub async fn logo(axum::extract::Path(source): axum::extract::Path<String>) -> Response {
    let file = LOGO_FILES
        .iter()
        .find(|(name, _)| *name == source)
        .map(|(_, file)| *file);
    match file {
        Some(file) => {
            let content_type = if file.ends_with(".png") {
                "image/png"
            } else {
                "image/x-icon"
            };
            let mut response = serve_file(&format!("logos/{file}"), content_type, false);
            // Python 版 logo 走独立缓存策略（_logo，无安全头，缓存一周）
            let headers = response.headers_mut();
            headers.remove(header::CACHE_CONTROL);
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=604800"),
            );
            response
        }
        None => error_404(),
    }
}

fn serve_file(path: &str, content_type: &str, cacheable: bool) -> Response {
    match Ui::get(path) {
        Some(file) => {
            let mut response = (
                StatusCode::OK,
                [(header::CONTENT_TYPE, content_type)],
                file.data,
            )
                .into_response();
            let headers = response.headers_mut();
            if cacheable {
                headers.insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, max-age=604800"),
                );
            } else {
                apply_security_headers(headers);
            }
            response
        }
        None => error_404(),
    }
}

/// 对齐 server.py `_respond` 的响应头集合（API 与静态资源同用）。
pub fn apply_security_headers(headers: &mut axum::http::HeaderMap) {
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; connect-src 'self'; img-src 'self' data:; \
             style-src 'self'; script-src 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
}

fn error_404() -> Response {
    let body = serde_json::json!({ "error": "invalid request" });
    let mut response = (StatusCode::NOT_FOUND, axum::Json(body)).into_response();
    apply_security_headers(response.headers_mut());
    response
}

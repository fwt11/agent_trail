//! 鉴权中间件：Host / key / Origin 三层校验（语义对齐 server.py:879-887）。

use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::SharedState;

pub async fn guard(State(state): State<SharedState>, request: Request, next: Next) -> Response {
    // 1) Host 头必须精确等于 127.0.0.1:{port}（防 DNS rebinding），
    //    对所有请求生效（Python 版 _valid_host 同样全量生效）。
    let host_ok = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(|value| value == state.host_header)
        .unwrap_or(false);
    if !host_ok {
        return reject();
    }
    // 2) /api/* 需要 key 头（恒时比较）
    let path = request.uri().path();
    if path.starts_with("/api/") {
        let key_ok = request
            .headers()
            .get("X-Session-Trail-Key")
            .and_then(|value| value.to_str().ok())
            .map(|value| constant_time_eq(value, &state.key))
            .unwrap_or(false);
        if !key_ok {
            return reject();
        }
        // 3) POST 额外要求 Origin == base_url
        if request.method() == axum::http::Method::POST {
            let origin_ok = request
                .headers()
                .get(header::ORIGIN)
                .and_then(|value| value.to_str().ok())
                .map(|value| value == state.base_url)
                .unwrap_or(false);
            if !origin_ok {
                return reject();
            }
        }
    }
    next.run(request).await
}

fn reject() -> Response {
    let body = serde_json::json!({ "error": "request rejected" });
    (StatusCode::FORBIDDEN, axum::Json(body)).into_response()
}

/// `secrets.compare_digest` 等价的恒时比较（长度不等直接失败，
/// 与 Python compare_digest 对 str 的行为一致）。
fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::constant_time_eq;

    #[test]
    fn constant_time_eq_matches_python_semantics() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "abcd"));
        assert!(!constant_time_eq("", "x"));
        assert!(constant_time_eq("", ""));
    }
}

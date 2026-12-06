//! server._chat_* 的 Rust 对应物：应用内聊天全套端点 + SSE 流。

use std::collections::HashMap;

use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::sse::Event as SseEvent;
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_core::Stream;
use serde_json::Value;
use std::convert::Infallible;

use super::SharedState;

fn chat_unavailable() -> Response {
    let mut response = (
        StatusCode::CONFLICT,
        Json(serde_json::json!({"status": "unavailable", "message": "chat disabled"})),
    )
        .into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

fn chat_error(message: &str) -> Response {
    let mut payload = serde_json::json!({"status": "unavailable", "message": message});
    // 错误码化（阶段 1，渐进）：已知错误串补稳定 code，前端按 errcode.* 显示本地化文案。
    // 键必须与 manager.rs 里的错误字面量保持一致。
    if let Some(code) = error_code_for(message) {
        payload["code"] = Value::from(code);
    }
    let mut response = (StatusCode::CONFLICT, Json(payload)).into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

/// manager 错误串 → 稳定错误码
fn error_code_for(message: &str) -> Option<&'static str> {
    match message {
        "thread not found" => Some("thread_not_found"),
        "attachment not found" => Some("attachment_not_found"),
        "workdir does not exist" => Some("workdir_missing"),
        "session not found" => Some("session_not_found"),
        "overlay not found" => Some("overlay_not_found"),
        "overlay ref corrupted" => Some("overlay_corrupted"),
        "no underlay layers for this workdir" | "overlay has no layers" => {
            Some("overlay_no_layers")
        }
        "chat unsupported for source" => Some("source_unsupported"),
        _ => None,
    }
}

fn invalid_request() -> Response {
    let mut response = (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({"error": "invalid request"})),
    )
        .into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

fn one(query: &HashMap<String, Vec<String>>, key: &str) -> Result<Option<String>, Response> {
    match query.get(key) {
        None => Ok(None),
        Some(values) if values.len() == 1 => {
            if values[0].len() > 1000 {
                Err(invalid_request())
            } else {
                Ok(Some(values[0].clone()))
            }
        }
        Some(_) => Err(invalid_request()),
    }
}

fn payload_object(body: &axum::extract::Json<Value>) -> Result<&serde_json::Map<String, Value>, Response> {
    body.0.as_object().ok_or_else(invalid_request)
}

fn str_field<'a>(
    payload: &'a serde_json::Map<String, Value>,
    key: &str,
    max_len: usize,
) -> Result<&'a str, Response> {
    match payload.get(key).and_then(Value::as_str) {
        Some(value) if !value.is_empty() && value.len() <= max_len => Ok(value),
        _ => Err(invalid_request()),
    }
}

fn optional_str_field<'a>(
    payload: &'a serde_json::Map<String, Value>,
    key: &str,
    max_len: usize,
) -> Result<Option<&'a str>, Response> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.len() <= max_len => Ok(Some(value.as_str())),
        _ => Err(invalid_request()),
    }
}

#[allow(dead_code)] // 无 runtime 时兜底
pub async fn chat_capabilities() -> Response {
    json_response(serde_json::json!({ "agents": [] }))
}

pub async fn chat_capabilities_real(State(state): State<SharedState>) -> Response {
    let mut agents = state
        .runtime
        .chat
        .as_ref()
        .map(|chat| Value::Array(chat.capabilities()))
        .unwrap_or_else(|| Value::Array(Vec::new()));
    // 额度油表（阶段 1 接线）：本机 quota 快照按 source 挂到对应 agent。
    // 无快照的 agent 保持无 quota 字段（诚实缺省：无信息 ≠ 正常）。
    if let (Some(data_dir), Some(agent_list)) =
        (state.runtime.data_dir.as_ref(), agents.as_array_mut())
    {
        let snapshot = crate::quota::snapshot(data_dir, None);
        for agent in agent_list.iter_mut() {
            let source = agent
                .get("source")
                .and_then(Value::as_str)
                .map(String::from);
            if let (Some(source), Some(object)) = (source, agent.as_object_mut()) {
                if let Some(entry) = snapshot.get(&source) {
                    object.insert("quota".to_string(), entry.clone());
                }
            }
        }
    }
    json_response(serde_json::json!({ "agents": agents }))
}

pub async fn chat_threads(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    // ?hidden=true 只看隐藏线程（侧栏「已隐藏对话」恢复面板）
    let hidden_only = super::api::parse_query(raw.as_deref())
        .get("hidden")
        .and_then(|values| values.last())
        .map(|value| value == "true" || value == "1")
        .unwrap_or(false);
    let threads = state
        .runtime
        .chat
        .as_ref()
        .map(|chat| chat.list_threads(hidden_only.then_some(true)))
        .transpose()
        .unwrap_or_default()
        .unwrap_or_default();
    let threads: Vec<Value> = threads
        .iter()
        .map(|thread| serde_json::to_value(thread).unwrap_or(Value::Null))
        .collect();
    // 审批可见性（阶段 1）：每线程挂起审批数，侧栏红点据此渲染
    let approval_counts = state
        .runtime
        .store
        .pending_approval_counts()
        .unwrap_or_default();
    let threads: Vec<Value> = threads
        .into_iter()
        .map(|mut thread| {
            if let (Some(id), Some(object)) = (
                thread.get("id").and_then(Value::as_str).map(String::from),
                thread.as_object_mut(),
            ) {
                if let Some(count) = approval_counts.get(&id) {
                    object.insert("approvals_pending".to_string(), Value::from(*count));
                }
            }
            thread
        })
        .collect();
    json_response(serde_json::json!({ "threads": threads }))
}

/// POST /api/chat/threads/hide {thread_id, hidden?=true}（软隐藏，可恢复）
pub async fn chat_threads_hide(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    let hidden = payload.get("hidden").and_then(Value::as_bool).unwrap_or(true);
    match chat.store.set_thread_hidden(thread_id, hidden) {
        Ok(0) => chat_error("thread not found"),
        Ok(_) => {
            let mut response = Json(serde_json::json!({ "status": "ok" })).into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// GET /api/chat/thread?id=：线程 + 消息（附件补 rel）+ underlay
pub async fn chat_thread(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = super::api::parse_query(raw.as_deref());
    let Some(thread_id) = one(&query, "id").ok().flatten() else {
        return invalid_request();
    };
    if thread_id.len() > 128 {
        return invalid_request();
    }
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(thread) = chat.get_thread(&thread_id) else {
        return invalid_request();
    };
    let Ok(messages) = state.runtime.store.thread_messages(&thread_id, 1000) else {
        return invalid_request();
    };
    // 附件补 rel（相对 uploads 根的引用）：前端据此经 /api/chat/file 回读
    let root = chat.uploads_root();
    let root_str = root.to_string_lossy().into_owned();
    let mut messages_value: Vec<Value> = Vec::new();
    for message in &messages {
        let mut message_value = serde_json::to_value(message).unwrap_or(Value::Null);
        if let Some(object) = message_value.as_object_mut() {
            if let Some(attachments) = object.get_mut("attachments").and_then(Value::as_array_mut) {
                for att in attachments.iter_mut() {
                    let Some(path_value) = att.get("path").and_then(Value::as_str) else {
                        continue;
                    };
                    if let Ok(resolved) = std::fs::canonicalize(path_value) {
                        let resolved_text = resolved.to_string_lossy().into_owned();
                        if let Some(relative) =
                            resolved_text.strip_prefix(&format!("{root_str}/"))
                        {
                            att["rel"] = Value::from(relative);
                        }
                    }
                }
            }
        }
        messages_value.push(message_value);
    }
    // underlay 接线（M2-7）：会话视图线程把 overlay_ref 里的 layers 物化为底层历史，
    // 前端按时间戳与本线程消息归并展示
    let underlay: Vec<Value> = if thread.overlay_ref.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str::<Value>(&thread.overlay_ref)
            .ok()
            .and_then(|overlay| overlay.get("layers").cloned())
            .and_then(|layers| serde_json::from_value::<Vec<Value>>(layers).ok())
            .map(|layers| chat.collect_underlay(&layers, &thread.workdir))
            .unwrap_or_default()
    };
    json_response(serde_json::json!({
        "thread": serde_json::to_value(thread).unwrap_or(Value::Null),
        "messages": messages_value,
        "underlay": underlay,
    }))
}

/// POST /api/chat/new
pub async fn chat_new(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(source) = str_field(payload, "source", 100) else {
        return invalid_request();
    };
    let workdir = match optional_str_field(payload, "workdir", 1000) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let title = match optional_str_field(payload, "title", 200) {
        Ok(value) => value,
        Err(response) => return response,
    };
    // settings 或顶层 mode/model/thinking
    let mut settings = serde_json::Map::new();
    match payload.get("settings") {
        None | Some(Value::Null) => {
            for key in ["mode", "model", "thinking"] {
                if let Some(value) = payload.get(key).and_then(Value::as_str) {
                    if !value.is_empty() {
                        settings.insert(key.to_string(), Value::from(value));
                    }
                }
            }
        }
        Some(Value::Object(object)) => {
            for (key, value) in object {
                let value_ok = key.len() <= 100
                    && !key.is_empty()
                    && value.as_str().map(|text| text.len() <= 200).unwrap_or(false);
                if !value_ok {
                    return invalid_request();
                }
                settings.insert(key.clone(), value.clone());
            }
        }
        Some(_) => return invalid_request(),
    }
    let respect_quota = payload.get("respect_quota").and_then(Value::as_bool).unwrap_or(false);
    match chat.create_thread(source, workdir, title, &settings, respect_quota) {
        Ok(thread) => {
            let mut response = Json(
                serde_json::json!({ "thread": serde_json::to_value(thread).unwrap_or(Value::Null) }),
            )
                .into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// POST /api/chat/send：prompt + 附件双通道（path 零拷贝 / upload 落盘）
pub async fn chat_send(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    let prompt = match payload.get("prompt").and_then(Value::as_str) {
        Some(prompt) if prompt.len() <= super::CHAT_BODY_MAX => prompt,
        _ => return invalid_request(),
    };
    // Python 版 payload.get("attachments") or []——缺省即空列表
    let raw_attachments = payload
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if raw_attachments.len() > 8 {
        return invalid_request();
    }
    use base64::Engine as _;
    let mut attachments: Vec<Value> = Vec::new();
    let mut total_bytes = 0usize;
    for att in &raw_attachments {
        let Some(att) = att.as_object() else {
            return invalid_request();
        };
        let kind = att.get("kind").and_then(Value::as_str);
        let Ok(name) = str_field(att, "name", 200) else {
            return invalid_request();
        };
        let mime = match att.get("mime") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) if value.len() <= 100 => Some(value.as_str()),
            _ => return invalid_request(),
        };
        match kind {
            Some("path") => {
                // 同机零拷贝：文件浏览器/拖拽给出真实路径，agent 直读原文件
                let Ok(path_value) = str_field(att, "path", 1024) else {
                    return invalid_request();
                };
                let expanded = match path_value.strip_prefix("~/") {
                    Some(rest) => match dirs::home_dir() {
                        Some(home) => home.join(rest),
                        None => std::path::PathBuf::from(path_value),
                    },
                    None => std::path::PathBuf::from(path_value),
                };
                if !expanded.is_file() {
                    // 文件夹 / 已被移动删除的文件：在这挡下
                    return chat_error("attachment not found");
                }
                attachments.push(serde_json::json!({
                    "kind": "path",
                    "name": name,
                    "path": path_value,
                    "mime": mime.unwrap_or(""),
                }));
            }
            Some("upload") => {
                // 拖拽/粘贴/跨机：浏览器只有内容，落盘到 chat_uploads/<线程>/
                let Some(data) = att.get("data").and_then(Value::as_str) else {
                    return invalid_request();
                };
                let decoded = match base64::engine::general_purpose::STANDARD.decode(data) {
                    Ok(decoded) => decoded,
                    Err(_) => return invalid_request(),
                };
                total_bytes += decoded.len();
                if total_bytes > 20 * 1024 * 1024 {
                    return invalid_request();
                }
                match chat.save_upload(thread_id, name, &decoded) {
                    Ok(saved) => {
                        attachments.push(serde_json::json!({
                            "kind": "upload",
                            "name": name,
                            "path": saved.to_string_lossy(),
                            "mime": mime.unwrap_or(""),
                        }));
                    }
                    Err(error) => return chat_error(&error.to_string()),
                }
            }
            _ => return invalid_request(),
        }
    }
    match chat.start_turn(thread_id, prompt, &attachments) {
        Ok(task_id) => {
            let mut response = Json(serde_json::json!({ "task_id": task_id })).into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// POST /api/chat/cancel
pub async fn chat_cancel(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(task_id) = str_field(payload, "task_id", 128) else {
        return invalid_request();
    };
    let cancelled = chat.cancel(task_id);
    json_response(serde_json::json!({
        "status": if cancelled { "cancelled" } else { "unknown_task" },
    }))
}

/// GET /api/chat/config?thread_id=
pub async fn chat_config(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = super::api::parse_query(raw.as_deref());
    let Some(thread_id) = one(&query, "thread_id").ok().flatten() else {
        return invalid_request();
    };
    let options = asyncmove(state, &thread_id).await;
    json_response(serde_json::json!({ "configOptions": options }))
}

async fn asyncmove(state: SharedState, thread_id: &str) -> Vec<Value> {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return Vec::new();
    };
    let thread = match chat.get_thread(thread_id) {
        Ok(thread) => thread,
        Err(_) => return Vec::new(),
    };
    if let Some(client) = chat.acp_client(&thread.id) {
        return client.config_options();
    }
    let backends = crate::chat::parsers::chat_backends();
    let Some(backend) = backends.get(thread.source.as_str()) else {
        return Vec::new();
    };
    let Some(command) = backend.resolve_acp_command() else {
        return Vec::new();
    };
    chat.thread_config_options(&thread, &command).await
}

/// GET /api/chat/config-defaults?source=（起始页；无缓存时后台预建）
pub async fn chat_config_defaults(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = super::api::parse_query(raw.as_deref());
    let Some(source) = one(&query, "source").ok().flatten() else {
        return invalid_request();
    };
    if let Some(chat) = state.runtime.chat.as_ref() {
        let options = chat.source_config(&source);
        if options.is_empty() {
            chat.prefetch_session(&source);
            return json_response(serde_json::json!({ "configOptions": options }));
        }
        return json_response(serde_json::json!({ "configOptions": options }));
    }
    json_response(serde_json::json!({ "configOptions": [] }))
}

/// GET /api/chat/config-refresh?source=
pub async fn chat_config_refresh(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = super::api::parse_query(raw.as_deref());
    let Some(source) = one(&query, "source").ok().flatten() else {
        return invalid_request();
    };
    if let Some(chat) = state.runtime.chat.as_ref() {
        chat.prefetch_session(&source);
        return json_response(
            serde_json::json!({ "configOptions": chat.source_config(&source) }),
        );
    }
    json_response(serde_json::json!({ "configOptions": [] }))
}

/// GET /api/chat/approvals?thread_id=
pub async fn chat_approvals(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = super::api::parse_query(raw.as_deref());
    let Some(thread_id) = one(&query, "thread_id").ok().flatten() else {
        return invalid_request();
    };
    let approvals = state
        .runtime
        .chat
        .as_ref()
        .map(|chat| chat.pending_approvals(&thread_id))
        .unwrap_or_default();
    json_response(serde_json::json!({ "approvals": approvals }))
}

/// POST /api/chat/approvals/decision
pub async fn chat_approval_decision(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(approval_id) = str_field(payload, "id", 128) else {
        return invalid_request();
    };
    let option_id = match payload.get("option_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if value.len() <= 200 => Some(value.as_str()),
        _ => return invalid_request(),
    };
    let decided = chat.decide_approval(approval_id, option_id);
    json_response(
        serde_json::json!({ "status": if decided { "decided" } else { "unknown_approval" } }),
    )
}

/// POST /api/chat/agent：换 Agent 继续
pub async fn chat_agent(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    let Ok(new_source) = str_field(payload, "agent", 100) else {
        return invalid_request();
    };
    match chat.set_thread_agent(thread_id, new_source) {
        Ok(thread) => {
            let mut response = Json(
                serde_json::json!({ "thread": serde_json::to_value(thread).unwrap_or(Value::Null) }),
            )
                .into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// POST /api/chat/settings
pub async fn chat_settings(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    let mut values = serde_json::Map::new();
    match payload.get("settings") {
        Some(Value::Object(object)) => values.extend(object.clone()),
        _ => {
            // 兼容旧字段：mode/model/thinking 顶层键
            for key in ["mode", "model", "thinking"] {
                if let Some(value) = payload.get(key) {
                    values.insert(key.to_string(), value.clone());
                }
            }
        }
    }
    match chat.set_thread_settings(thread_id, &values).await {
        Ok(()) => json_response(serde_json::json!({ "status": "ok" })),
        Err(error) => chat_error(&error.to_string()),
    }
}

/// POST /api/chat/messages/delete：回滚重问
/// POST /api/chat/threads/rename {thread_id, title}（Rust 版专属，status.thread_actions 开关）
pub async fn chat_threads_rename(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    let Some(raw) = payload.get("title").and_then(Value::as_str) else {
        return invalid_request();
    };
    let title = raw.trim();
    if title.is_empty() || title.chars().count() > 60 {
        return invalid_request();
    }
    match chat.rename_thread(thread_id, title) {
        Ok(thread) => {
            let mut response = Json(serde_json::json!({ "status": "ok", "thread": thread })).into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// POST /api/chat/threads/delete {thread_id}（物理删除线程及其消息/审批/上传目录）
pub async fn chat_threads_delete(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    match chat.delete_thread(thread_id) {
        Ok(()) => {
            let mut response = Json(serde_json::json!({ "status": "ok" })).into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

pub async fn chat_messages_delete(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    let Some(message_id) = payload.get("message_id").and_then(Value::as_i64).filter(|id| *id >= 1)
    else {
        return invalid_request();
    };
    match chat.delete_messages_from(thread_id, message_id) {
        Ok(deleted) => {
            let mut response = Json(serde_json::json!({ "deleted": deleted })).into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// GET /api/quota
pub async fn quota(State(state): State<SharedState>) -> Response {
    let quota = state
        .runtime
        .data_dir
        .as_ref()
        .map(|data_dir| crate::quota::snapshot(data_dir, None))
        .unwrap_or(Value::Null);
    json_response(serde_json::json!({ "quota": quota }))
}

/// GET /api/chat/file?name=（相对 uploads 根的引用；防任意读取）
pub async fn chat_file(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    use axum::http::header;
    let query = super::api::parse_query(raw.as_deref());
    let Ok(Some(relative)) = one(&query, "name") else {
        return invalid_request();
    };
    if relative.is_empty() || relative.len() > 300 || relative.contains("..") {
        return invalid_request();
    }
    let Some(chat) = state.runtime.chat.as_ref() else {
        return invalid_request();
    };
    let root = chat.uploads_root();
    let Ok(resolved_root) = root.canonicalize() else {
        return invalid_request();
    };
    let target = resolved_root.join(relative);
    let Ok(target) = target.canonicalize() else {
        return invalid_request();
    };
    if !target.starts_with(&resolved_root) {
        return invalid_request();
    }
    if !target.is_file() {
        return invalid_request();
    }
    let Ok(content) = std::fs::read(&target) else {
        return invalid_request();
    };
    let mime = match target.extension().and_then(|ext| ext.to_str()) {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        Some("md") | Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    let mut response = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, mime)],
        content,
    )
        .into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

/// GET /api/chat/stream?task=：SSE 按游标重放，不消费元素
/// （多客户端/断线重连安全；空闲 15s 发 ping；任务结束且游标到尾即关闭）
pub async fn chat_stream(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    use axum::response::Sse;
    let query = super::api::parse_query(raw.as_deref());
    let Some(task_id) = one(&query, "task").ok().flatten() else {
        return invalid_request();
    };
    let Some(turn) = state
        .runtime
        .chat
        .as_ref()
        .and_then(|chat| chat.subscribe(&task_id))
    else {
        return invalid_request();
    };
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<SseEvent, Infallible>> + Send>> =
        Box::pin(async_stream::stream! {
            let mut cursor: usize = 0;
            loop {
                let (events, finished) = turn.snapshot_from(cursor);
                let pending = !events.is_empty();
                for event in events {
                    cursor += 1;
                    let data = serde_json::to_string(&event).unwrap_or_default();
                    yield Ok(SseEvent::default().data(data));
                }
                if finished && cursor >= turn.snapshot_from(0).0.len() {
                    break;
                }
                if !pending && !turn.is_finished() {
                    yield Ok(SseEvent::default().comment("ping"));
                }
                turn.wait().await;
            }
        });
    let mut response = Sse::new(stream).into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

fn json_response(body: Value) -> Response {
    let mut response = Json(body).into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}


/// POST /api/chat/handoff：从源会话/线程生成交接文档并派生新线程
pub async fn chat_handoff(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(source_session) = str_field(payload, "source_session", 1100) else {
        return invalid_request();
    };
    let Ok(target_source) = str_field(payload, "target_source", 100) else {
        return invalid_request();
    };
    let workdir = match optional_str_field(payload, "workdir", 1000) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let polish = payload.get("polish").and_then(Value::as_bool).unwrap_or(false);
    match chat
        .create_handoff_thread(source_session, target_source, workdir, polish)
        .await
    {
        Ok((thread, stats, brief_path, transcript_path)) => {
            let mut response = Json(serde_json::json!({
                "thread": serde_json::to_value(thread).unwrap_or(Value::Null),
                "stats": stats,
                "brief_path": brief_path.to_string_lossy(),
                "transcript_path": transcript_path.to_string_lossy(),
            }))
                .into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// POST /api/chat/overlay：会话视图
pub async fn chat_overlay(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(target_source) = str_field(payload, "target_source", 100) else {
        return invalid_request();
    };
    let Ok(workdir) = str_field(payload, "workdir", 1000) else {
        return invalid_request();
    };
    let layers = payload.get("layers").and_then(Value::as_array).cloned();
    let title = match optional_str_field(payload, "title", 100) {
        Ok(value) => value,
        Err(response) => return response,
    };
    match chat.create_overlay_thread(target_source, Some(workdir), layers, title) {
        Ok((thread, stats, overlay_path)) => {
            let mut response = Json(serde_json::json!({
                "thread": serde_json::to_value(thread).unwrap_or(Value::Null),
                "stats": stats,
                "overlay_path": overlay_path.to_string_lossy(),
            }))
                .into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

/// POST /api/chat/overlay/refresh：重新物化视图底层
pub async fn chat_overlay_refresh(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(chat) = state.runtime.chat.as_ref() else {
        return chat_unavailable();
    };
    let Ok(payload) = payload_object(&body) else {
        return invalid_request();
    };
    let Ok(thread_id) = str_field(payload, "thread_id", 128) else {
        return invalid_request();
    };
    match chat.refresh_overlay(thread_id) {
        Ok(stats) => {
            let mut response = Json(serde_json::json!({ "stats": stats })).into_response();
            super::embed::apply_security_headers(response.headers_mut());
            response
        }
        Err(error) => chat_error(&error.to_string()),
    }
}

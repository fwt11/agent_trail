//! API 端点实现：真实数据端点（status/sessions/search/messages/refresh/
//! workdir/skills）+ 诚实空桩（聊天/额度/更新——M2 接入）。

use std::collections::HashMap;

use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::Value;

use super::SharedState;

/// 以 Python parse_qs 的语义解析查询串：多值保留全部出现，
/// 单值也是长度为 1 的列表（axum 的 Query<HashMap<String, Vec<String>>>
/// 不接受单值，故手工解析）。
pub fn parse_query(raw: Option<&str>) -> HashMap<String, Vec<String>> {
    use form_urlencoded::parse;
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(raw) = raw {
        for (key, value) in parse(raw.as_bytes()) {
            map.entry(key.into_owned()).or_default().push(value.into_owned());
        }
    }
    map
}

fn json_response(body: Value) -> Response {
    let mut response = Json(body).into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

fn invalid_request() -> Response {
    let mut response = (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({ "error": "invalid request" })),
    )
        .into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

/// server._one：单值参数；缺失返回 None，重复/超长报 invalid request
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

/// Python `query["sources"][-1]`：重复出现取最后一个
fn last(query: &HashMap<String, Vec<String>>, key: &str) -> Option<String> {
    query.get(key).and_then(|values| values.last().cloned())
}

/// Python `query.get("source", [])`：所有出现都收进列表
fn all_values(query: &HashMap<String, Vec<String>>, key: &str) -> Vec<String> {
    query
        .get(key)
        .map(|values| values.iter().filter(|v| !v.is_empty()).cloned().collect())
        .unwrap_or_default()
}

/// server._integer：可解析且落在 [min, max]
fn integer(
    query: &HashMap<String, Vec<String>>,
    key: &str,
    default: i64,
    minimum: i64,
    maximum: i64,
) -> Result<i64, Response> {
    let Some(raw) = one(query, key)? else {
        return Ok(default);
    };
    let Ok(value) = raw.parse::<i64>() else {
        return Err(invalid_request());
    };
    if !(minimum..=maximum).contains(&value) {
        return Err(invalid_request());
    }
    Ok(value)
}

/// server._date_filter：ISO 字符串归一化为 UTC ISO（naive 按 UTC 处理）
fn date_filter(
    query: &HashMap<String, Vec<String>>,
    key: &str,
) -> Result<Option<String>, Response> {
    let Some(raw) = one(query, key)? else {
        return Ok(None);
    };
    let normalized = raw.replace('Z', "+00:00").replace(' ', "T");
    match chrono::DateTime::parse_from_rfc3339(&normalized) {
        Ok(stamp) => Ok(Some(stamp.to_rfc3339_opts(chrono::SecondsFormat::Micros, false))),
        Err(_) => Err(invalid_request()),
    }
}

/// 对齐 server._status（M1：chat 恒 false，version 为桌面版版本号）
pub async fn status(State(state): State<SharedState>) -> Response {
    let runtime = &state.runtime;
    let sources: Vec<Value> = runtime
        .scanner
        .statuses()
        .iter()
        .map(|status| serde_json::to_value(status).unwrap_or(Value::Null))
        .collect();
    let scanned: Vec<String> = sources
        .iter()
        .filter_map(|status| status.get("last_scanned_at").and_then(Value::as_str))
        .filter_map(|text| if text.is_empty() { None } else { Some(text.to_string()) })
        .collect();
    let last_scanned_at = scanned.iter().max().cloned();
    let session_count = runtime.store.session_count().unwrap_or(0);
    json_response(serde_json::json!({
        "sources": sources,
        "last_scanned_at": last_scanned_at,
        "session_count": session_count,
        "content_enabled": runtime.content_enabled,
        "fts_available": runtime.store.fts_available(),
        "chat_enabled": runtime.chat_enabled,
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// 对齐 server._sessions：source（重复参数）+ sources（逗号分隔）合并，
/// 记录附加 workdir_exists / cli_available（M1 恒 false：聊天 CLI 未接入）。
pub async fn sessions(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let raw = parse_query(raw.as_deref());
    let mut sources: Vec<String> = all_values(&raw, "source");
    if let Some(joined) = last(&raw, "sources") {
        sources.extend(joined.split(',').filter(|part| !part.is_empty()).map(String::from));
    }
    let since = match date_filter(&raw, "since") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let until = match date_filter(&raw, "until") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let limit = match integer(&raw, "limit", 200, 1, 1000) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let offset = match integer(&raw, "offset", 0, 0, 1_000_000) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let workdir = match one(&raw, "workdir") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let text = match one(&raw, "query") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let filters = crate::models::SessionFilter {
        since,
        until,
        group: None, // Step2 接 /api/sessions?group= 参数
        sources,
        workdir,
        query: text,
        limit,
        offset,
    };
    let Ok(list) = state.runtime.store.list_sessions(&filters) else {
        return json_response(serde_json::json!({ "sessions": [] }));
    };
    let records: Vec<Value> = list
        .iter()
        .map(|session| {
            let mut record = serde_json::to_value(session).unwrap_or(Value::Null);
            if let Some(object) = record.as_object_mut() {
                object.insert(
                    "workdir_exists".to_string(),
                    Value::Bool(std::path::Path::new(&session.workdir).is_dir()),
                );
                // 对齐 Python：plan.kind=="cli" 且 executable 在 PATH 上
                let cli_available = state
                    .runtime
                    .scanner
                    .adapter(&session.source)
                    .map(|adapter| {
                        let plan = adapter.resume_plan(session);
                        plan.kind == "cli"
                            && plan
                                .executable
                                .as_deref()
                                .map(crate::launcher::which)
                                .unwrap_or(None)
                                .is_some()
                    })
                    .unwrap_or(false);
                object.insert("cli_available".to_string(), Value::Bool(cli_available));
            }
            record
        })
        .collect();
    json_response(serde_json::json!({ "sessions": records }))
}

/// 对齐 server._session_messages
pub async fn session_messages(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let raw = parse_query(raw.as_deref());
    let source = match one(&raw, "source") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let session_id = match one(&raw, "session_id") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let (Some(source), Some(session_id)) = (source, session_id) else {
        return invalid_request();
    };
    if !state.runtime.content_enabled {
        return json_response(serde_json::json!({ "status": "disabled" }));
    }
    json_response(
        state
            .runtime
            .indexer
            .session_payload(&source, &session_id),
    )
}

/// 对齐 server._search：hits 附加 session_title/workdir/updated_at
pub async fn search(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let raw = parse_query(raw.as_deref());
    let text = match one(&raw, "q") {
        Ok(value) => value.unwrap_or_default(),
        Err(response) => return response,
    };
    let limit = match integer(&raw, "limit", 30, 1, 100) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !state.runtime.content_enabled {
        return json_response(serde_json::json!({ "available": false, "fts": false, "hits": [] }));
    }
    let Ok(hits) = state.runtime.store.search_content(&text, limit) else {
        return json_response(serde_json::json!({ "available": true, "fts": state.runtime.store.fts_available(), "hits": [] }));
    };
    let records: Vec<Value> = hits
        .iter()
        .map(|hit| {
            let session = state
                .runtime
                .store
                .get_session(&hit.source, &hit.session_id)
                .ok()
                .flatten();
            serde_json::json!({
                "source": hit.source,
                "session_id": hit.session_id,
                "seq": hit.seq,
                "role": hit.role,
                "snippet": hit.snippet,
                "session_title": session.as_ref().and_then(|s| s.title.clone()),
                "workdir": session.as_ref().map(|s| s.workdir.clone()),
                "updated_at": session.as_ref().map(|s| s.updated_at.clone()),
            })
        })
        .collect();
    json_response(serde_json::json!({
        "available": true,
        "fts": state.runtime.store.fts_available(),
        "hits": records,
    }))
}

/// 对齐 server._workdir_sessions：workdir 归一化后查询
pub async fn workdir_sessions(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let raw = parse_query(raw.as_deref());
    let workdir = match one(&raw, "workdir") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(workdir) = workdir else {
        return invalid_request();
    };
    let normalized = crate::models::normalize_path(&workdir);
    let sessions = state
        .runtime
        .store
        .list_workdir_sessions(&workdir, &normalized, 50)
        .unwrap_or_default();
    json_response(serde_json::json!({ "sessions": sessions }))
}

pub async fn skills_scan(State(_state): State<SharedState>) -> Response {
    let home = dirs::home_dir().unwrap_or_default();
    json_response(crate::skills::scan_skills(&home))
}

/// 对齐 server._refresh（POST）：同步扫描 + 索引，返回最新 status
pub async fn refresh(State(state): State<SharedState>) -> Response {
    state.runtime.refresh();
    status(State(state)).await
}

/// 对齐 server._fs_list：文件/文件夹选择器的服务端目录浏览
pub async fn fs_list(
    State(state): State<SharedState>,
    RawQuery(raw): RawQuery,
) -> Response {
    let raw = parse_query(raw.as_deref());
    let requested = match one(&raw, "path") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let home = dirs::home_dir().unwrap_or_default();
    let mut path = match requested {
        Some(raw) => {
            let expanded = raw
                .strip_prefix("~/")
                .map(|rest| home.join(rest))
                .unwrap_or_else(|| std::path::PathBuf::from(&raw));
            if expanded.is_absolute() {
                expanded
            } else {
                home.join(expanded)
            }
        }
        None => home.clone(),
    };
    path = crate::models::normalize_path(&path.to_string_lossy()).into();
    if !path.is_dir() {
        return invalid_request();
    }
    let include_files = match one(&raw, "files") {
        Ok(value) => value.is_some(),
        Err(response) => return response,
    };
    let mut entries: Vec<Value> = Vec::new();
    let Ok(reader) = std::fs::read_dir(&path) else {
        return json_response(serde_json::json!({ "error": "unreadable directory" }));
    };
    let mut children: Vec<std::path::PathBuf> = reader.flatten().map(|entry| entry.path()).collect();
    children.sort_by_key(|child| {
        child
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    for child in children {
        if child.is_dir() {
            entries.push(serde_json::json!({
                "name": child.file_name().unwrap_or_default().to_string_lossy(),
                "path": child.to_string_lossy(),
                "is_dir": true,
            }));
        } else if include_files {
            match child.symlink_metadata() {
                Ok(metadata) => entries.push(serde_json::json!({
                    "name": child.file_name().unwrap_or_default().to_string_lossy(),
                    "path": child.to_string_lossy(),
                    "is_dir": false,
                    "size": metadata.len(),
                })),
                Err(_) => continue,
            }
        }
    }
    entries.truncate(400);
    let parent = path.parent().map(|parent| parent.to_path_buf());
    let parent = parent.filter(|parent| parent != &path);
    let recents = state.runtime.store.list_recent_workdirs(8).unwrap_or_default();
    json_response(serde_json::json!({
        "path": path.to_string_lossy(),
        "parent": parent.map(|parent| parent.to_string_lossy().into_owned()),
        "home": home.to_string_lossy(),
        "recents": recents,
        "entries": entries,
    }))
}

/// 对齐 server._resume（POST）：回原会话（终端拉起）
pub async fn resume(
    State(state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(payload) = body.0.as_object() else {
        return invalid_request();
    };
    let source = payload.get("source").and_then(Value::as_str);
    let session_id = payload.get("session_id").and_then(Value::as_str);
    let valid = matches!((source, session_id), (Some(source), Some(session_id))
        if !source.is_empty() && !session_id.is_empty()
            && source.len() <= 100 && session_id.len() <= 1000);
    if !valid {
        return invalid_request();
    }
    let source = source.unwrap_or_default();
    let session_id = session_id.unwrap_or_default();
    let session = state
        .runtime
        .store
        .get_session(source, session_id)
        .ok()
        .flatten();
    let adapter = state.runtime.scanner.adapter(source);
    let (Some(session), Some(adapter)) = (session, adapter) else {
        return unavailable_response(StatusCode::NOT_FOUND, "session_not_found");
    };
    if session.source_missing {
        return unavailable_response(StatusCode::CONFLICT, "session_source_missing");
    }
    let plan = adapter.resume_plan(&session);
    if plan.kind != "cli" {
        return unavailable_response(StatusCode::CONFLICT, "session_view_only");
    }
    let launcher = crate::launcher::TerminalLauncher::default();
    let result = launcher.launch(&plan);
    if !result.ok {
        return unavailable_response(StatusCode::CONFLICT, &result.message);
    }
    json_response(serde_json::json!({
        "status": "launched",
        "message": result.message,
    }))
}

fn unavailable_response(code: StatusCode, message: &str) -> Response {
    let mut response = (
        code,
        Json(serde_json::json!({ "status": "unavailable", "message": message })),
    )
        .into_response();
    super::embed::apply_security_headers(response.headers_mut());
    response
}

/// 对齐 server._skills_install：路径白名单校验 + symlink 安装。
pub async fn skills_install(
    State(_state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(payload) = body.0.as_object() else {
        return invalid_request();
    };
    let Some(skill_path) = payload.get("skill_path").and_then(Value::as_str) else {
        return invalid_request();
    };
    if skill_path.is_empty() || skill_path.len() > 1024 {
        return invalid_request();
    }
    let Some(agents) = payload.get("agents").and_then(Value::as_array) else {
        return invalid_request();
    };
    if agents.is_empty() || agents.len() > 8 {
        return invalid_request();
    }
    let home = dirs::home_dir().unwrap_or_default();
    // 白名单：hub_path + 各 present[].path（resolve 后比对）
    let matrix = crate::skills::scan_skills(&home);
    let mut known: Vec<String> = Vec::new();
    if let Some(skills) = matrix["skills"].as_array() {
        for skill in skills {
            if let Some(hub_path) = skill["hub_path"].as_str() {
                known.push(hub_path.to_string());
            }
            if let Some(present) = skill["present"].as_object() {
                for entry in present.values() {
                    if let Some(path) = entry.get("path").and_then(Value::as_str) {
                        known.push(path.to_string());
                    }
                }
            }
        }
    }
    let Ok(resolved) = std::path::Path::new(skill_path).canonicalize() else {
        return invalid_request();
    };
    let resolved_text = resolved.to_string_lossy().into_owned();
    let known_resolved: Vec<String> = known
        .iter()
        .filter_map(|path| std::path::Path::new(path).canonicalize().ok())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    if !known_resolved.contains(&resolved_text) {
        return invalid_request();
    }
    let cleaned: Vec<String> = agents
        .iter()
        .filter_map(Value::as_str)
        .filter(|agent| crate::skills::AGENT_SKILL_DIRS.iter().any(|(key, _)| key == agent))
        .map(String::from)
        .collect();
    if cleaned.is_empty() {
        return invalid_request();
    }
    match crate::skills::install_skill(&home, &resolved_text, &cleaned) {
        Ok(result) => json_response(serde_json::json!({
            "installed": result["installed"],
            "skipped": result["skipped"],
            "skills": crate::skills::scan_skills(&home)["skills"],
        })),
        Err(message) => unavailable_response(StatusCode::CONFLICT, &message),
    }
}

pub async fn skills_remove(
    State(_state): State<SharedState>,
    body: axum::extract::Json<Value>,
) -> Response {
    let Some(payload) = body.0.as_object() else {
        return invalid_request();
    };
    let Some(skill_name) = payload.get("skill_name").and_then(Value::as_str) else {
        return invalid_request();
    };
    if skill_name.is_empty() || skill_name.len() > 120 {
        return invalid_request();
    }
    let Some(agents) = payload.get("agents").and_then(Value::as_array) else {
        return invalid_request();
    };
    if agents.is_empty() || agents.len() > 8 {
        return invalid_request();
    }
    let confirm_entity = payload
        .get("confirm_entity")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cleaned: Vec<String> = agents
        .iter()
        .filter_map(Value::as_str)
        .filter(|agent| crate::skills::AGENT_SKILL_DIRS.iter().any(|(key, _)| key == agent))
        .map(String::from)
        .collect();
    if cleaned.is_empty() {
        return invalid_request();
    }
    let home = dirs::home_dir().unwrap_or_default();
    match crate::skills::remove_skill(&home, skill_name, &cleaned, confirm_entity) {
        Ok(result) => json_response(serde_json::json!({
            "removed": result["removed"],
            "skipped_entity": result["skipped_entity"],
            "skills": crate::skills::scan_skills(&home)["skills"],
        })),
        Err(message) => unavailable_response(StatusCode::CONFLICT, &message),
    }
}

/// update 缓存目录：随 --data-dir（默认 ~/.session-trail）
fn update_data_dir(state: &SharedState) -> std::path::PathBuf {
    state
        .runtime
        .data_dir
        .clone()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join(".session-trail")
        })
}

/// 托盘/启动检查后的缓存结果（本端点自身不外呼网络，对齐 server.py `_update_status`）。
pub async fn update_status(State(state): State<SharedState>) -> Response {
    let data_dir = update_data_dir(&state);
    let current = crate::update::current_version();
    let cached = crate::update::read_cache(&data_dir);
    let latest = cached
        .as_ref()
        .and_then(|cache| cache.get("latest"))
        .and_then(Value::as_str)
        .map(str::to_string);
    json_response(serde_json::json!({
        "current": current,
        "latest": latest,
        "has_update": crate::update::has_update(&current, latest.as_deref()),
        "checked_at": cached
            .as_ref()
            .and_then(|cache| cache.get("checked_at"))
            .cloned()
            .unwrap_or(Value::Null),
        "cache_age": crate::update::cache_age(&data_dir),
        "error": cached
            .as_ref()
            .and_then(|cache| cache.get("error"))
            .cloned()
            .unwrap_or(Value::Null),
    }))
}

/// 显式检查更新（绕过缓存；前端角标过期时触发，对齐 server.py `_update_check`）。
pub async fn update_check(State(state): State<SharedState>) -> Response {
    let data_dir = update_data_dir(&state);
    let current = crate::update::current_version();
    // 阻塞网络调用（10s 超时）移出异步上下文
    let latest = tokio::task::spawn_blocking(move || crate::update::latest_version(&data_dir, true))
        .await
        .unwrap_or(None);
    json_response(serde_json::json!({
        "current": current,
        "latest": latest,
        "has_update": crate::update::has_update(&current, latest.as_deref()),
    }))
}

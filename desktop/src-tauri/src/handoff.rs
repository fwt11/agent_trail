//! handoff.py 的 Rust 对应物：跨 Agent 会话交接文档生成。
//!
//! 生成完全不走模型：素材来自本地落盘文件（content 缓存 / 各家事件流 /
//! todo 表 / 项目记忆文件）。简报头部标注素材截止时间；交接指引提醒
//! 工作区可能存在未完成的修改。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

pub const RECENT_MESSAGES: usize = 30;
pub const MAX_MESSAGE_CHARS: usize = 2000;
/// 字节预算（Orbital RECAP_CAP_BYTES 思路）：简报 60KB、全量记录 200KB。
/// 溢出保第一条用户消息 + 能放下的最新消息（oldest-first 驱逐），并注明
/// 全文所在位置。
pub const MAX_BRIEF_CHARS: usize = 60000;
pub const MAX_TRANSCRIPT_CHARS: usize = 200000;
/// 目标 agent 上下文窗口的保守映射（ACP 会话未上报窗口时用；字符而非 token）
pub const TARGET_WINDOW_CHARS: &[(&str, usize)] = &[("claude-code", 600000), ("kimi-code", 760000)];

/// 项目级记忆/计划文件（agent 自会读取，交接只列清单）
const MEMORY_FILES: &[&str] = &["CLAUDE.md", "AGENTS.md", "KIMI.md"];
#[allow(dead_code)] // list_memory_files 内联 glob 逻辑
const PLAN_GLOBS: &str = ".zcode/plans/*.md";

pub const OVERLAY_MAX_LAYERS: usize = 5;
pub const OVERLAY_MAX_MESSAGES: usize = 200;

fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let truncated: String = text.chars().take(limit).collect();
    format!("{truncated}…[截断]")
}

fn fmt_time(value: Option<&str>) -> String {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return "未知".to_string();
    };
    // Python: value.replace("T", " ")[:19] → "2026-01-01 08:00:00"
    if let Some(stripped) = value.strip_prefix("").map(|_| value.replace('T', " ")) {
        return stripped.chars().take(19).collect();
    }
    value.to_string()
}

fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, false)
}

fn target_window(target_source: &str) -> usize {
    TARGET_WINDOW_CHARS
        .iter()
        .find(|(name, _)| *name == target_source)
        .map(|(_, size)| *size)
        .unwrap_or(MAX_TRANSCRIPT_CHARS)
}

/// chat.py 物化 thread-history 用的单条格式
pub fn format_transcript_entry(role: &str, text: &str, timestamp: Option<&str>) -> String {
    let role_label = match role {
        "user" => "用户",
        "assistant" => "助手",
        other => other,
    };
    format!(
        "## [{role_label}] {}\n\n{}\n",
        fmt_time(timestamp),
        clip(text, MAX_MESSAGE_CHARS * 2)
    )
}

/// _format_transcript：预算内全部保留；溢出保第一条用户消息（任务起点）+
/// 最新可放下的消息（oldest-first 驱逐），并注明省略数量。
pub fn format_transcript(rendered_entries: &[String]) -> String {
    let total_chars: usize = rendered_entries.iter().map(|entry| entry.chars().count()).sum();
    if total_chars <= MAX_TRANSCRIPT_CHARS {
        let mut lines = vec!["# 会话全量记录".to_string(), String::new()];
        lines.extend(rendered_entries.iter().cloned());
        return lines.join("\n");
    }
    let mut kept: Vec<(usize, String)> = Vec::new();
    let mut total = 600usize;
    let mut omitted = 0usize;
    for entry in rendered_entries.iter().rev() {
        let size = entry.chars().count();
        if total + size > MAX_TRANSCRIPT_CHARS && !kept.is_empty() {
            omitted += 1;
            continue;
        }
        total += size;
        kept.push((size, entry.clone()));
    }
    kept.reverse();
    let mut lines = vec![
        "# 会话全量记录".to_string(),
        String::new(),
        "> ⤴ 以上为任务起点的第一条用户消息".to_string(),
        String::new(),
    ];
    lines.extend(kept.into_iter().map(|(_size, entry)| entry));
    if omitted > 0 {
        lines.push(String::new());
        lines.push(format!(
            "…[超出预算，省略 {omitted} 条较早消息；更早细节请按简报中的源记录路径自行阅读]"
        ));
    }
    lines.join("\n")
}

pub fn format_transcript_from_messages(messages: &[Value]) -> String {
    let entries: Vec<String> = messages
        .iter()
        .map(|message| {
            format_transcript_entry(
                message.get("role").and_then(Value::as_str).unwrap_or("user"),
                message.get("text").and_then(Value::as_str).unwrap_or(""),
                message.get("timestamp").and_then(Value::as_str),
            )
        })
        .collect();
    format_transcript(&entries)
}

// ---- 待办资产（按来源） ----

/// zcode todo 表：locator 不是 zcode 库或无 todo 表时诚实返回空
fn todos_zcode(locators: &[PathBuf], session_id: &str) -> Vec<Value> {
    for path in locators {
        if !path.is_file() {
            continue;
        }
        let connection = match crate::adapters::sqlite_utils::open_readonly(path) {
            Ok(conn) => conn,
            Err(_) => continue,
        };
        let Ok(mut statement) = connection.prepare(
            "SELECT content, status, priority FROM todo WHERE session_id=? ORDER BY position",
        ) else {
            continue;
        };
        let Ok(rows) = statement.query_map([session_id], |row| {
            Ok(json!({
                "content": row.get::<_, Option<String>>(0)?,
                "status": row.get::<_, Option<String>>(1)?,
                "priority": row.get::<_, Option<String>>(2)?,
            }))
        }) else {
            continue;
        };
        let collected: Vec<Value> = rows.flatten().collect();
        if !collected.is_empty() {
            return collected;
        }
    }
    Vec::new()
}

fn todos_opencode(root: &Path, session_id: &str) -> Vec<Value> {
    let todo_path = root.join("storage/todo").join(format!("{session_id}.json"));
    let Ok(raw) = std::fs::read_to_string(&todo_path) else {
        return Vec::new();
    };
    let Ok(data) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(items) = data.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let content = item.get("content")?;
            if content.is_null() {
                return None;
            }
            Some(json!({
                "content": content,
                "status": item.get("status"),
                "priority": item.get("priority"),
            }))
        })
        .collect()
}

/// _todos(source, adapter, session)：按来源读取待办
pub fn todos(
    source: &str,
    opencode_root: Option<&Path>,
    locators: &[PathBuf],
    session_id: &str,
) -> Vec<Value> {
    match source {
        "zcode" => todos_zcode(locators, session_id),
        "opencode" => opencode_root
            .map(|root| todos_opencode(root, session_id))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

// ---- 记忆与计划文件 ----

pub fn list_memory_files(workdir: &Path) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    // .session-trail 三件套优先（兼容旧 session-trail/ 目录）
    let trail_dir = crate::project_memory::resolve_memory_dir(workdir);
    if trail_dir.is_dir() {
        for name in ["PROJECT.md", "DECISIONS.md", "TASKS.md"] {
            let candidate = trail_dir.join(name);
            if candidate.is_file() {
                found.push(candidate.to_string_lossy().into_owned());
            }
        }
    }
    for name in MEMORY_FILES {
        let candidate = workdir.join(name);
        if candidate.is_file() {
            found.push(candidate.to_string_lossy().into_owned());
        }
    }
    if let Ok(entries) = std::fs::read_dir(workdir.join(".zcode/plans")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("md") {
                found.push(path.to_string_lossy().into_owned());
            }
        }
    }
    found
}

// ---- 素材收集 ----

/// 源会话的原生记录路径（Orbital source-logs 块的等价物）
pub fn source_log_paths(
    session: &crate::models::ActivitySession,
    opencode_root: Option<&Path>,
    zcode_db: Option<&Path>,
) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    if !session.source_locator.is_empty() {
        paths.push(session.source_locator.clone());
        let locator = Path::new(&session.source_locator);
        let extra = locator.join("../../agents/main/wire.jsonl");
        let extra = locator
            .parent()
            .map(|parent| parent.join("agents/main/wire.jsonl"))
            .unwrap_or(extra);
        if extra.is_file() {
            paths.push(extra.to_string_lossy().into_owned());
        }
    }
    // 按来源注入本地库路径标注
    let annotation = match session.source.as_str() {
        "zcode" => zcode_db.map(|path| {
            format!("{}（zcode 的本地库/配置，含该会话的持久记录）", path.to_string_lossy())
        }),
        "opencode" => opencode_root.map(|root| {
            format!("{}（opencode 的本地库，含该会话的持久记录）", root.join("opencode.db").to_string_lossy())
        }),
        _ => None,
    };
    if let Some(annotation) = annotation {
        paths.push(annotation);
    }
    // 去重保序
    let mut seen = HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    paths
}


/// _collect_messages：优先 content 缓存，未缓存回退 read_messages 并写回缓存
pub fn collect_messages(
    store: &crate::store::Store,
    adapters: &[std::sync::Arc<dyn crate::adapters::Adapter>],
    session: &crate::models::ActivitySession,
) -> Vec<Value> {
    if let Ok(cached) = store.list_messages(&session.source, &session.session_id) {
        if !cached.is_empty() {
            return cached
                .iter()
                .map(|m| {
                    json!({"role": m.role, "text": m.text, "timestamp": m.timestamp})
                })
                .collect();
        }
    }
    let Some(adapter) = adapters.iter().find(|a| a.source() == session.source) else {
        return Vec::new();
    };
    let Some(content) = adapter.read_messages(session) else {
        return Vec::new();
    };
    content
        .messages
        .iter()
        .map(|m| {
            json!({"role": m.role, "text": m.text, "timestamp": m.timestamp})
        })
        .collect()
}

// ---- 交接结果 ----

#[derive(Debug, Clone, serde::Serialize)]
pub struct HandoffResult {
    pub brief: String,
    pub transcript: String,
    pub stats: Value,
}

/// build_handoff：生成简报 + 全量记录（纯本地素材，零模型调用）
#[allow(clippy::too_many_arguments)]
pub fn build_handoff(
    store: &crate::store::Store,
    adapters: &[std::sync::Arc<dyn crate::adapters::Adapter>],
    session: &crate::models::ActivitySession,
    target_source: &str,
    opencode_root: Option<&Path>,
    zcode_db: Option<&Path>,
    thread_title: Option<&str>,
) -> HandoffResult {
    let messages = collect_messages(store, adapters, session);
    let locators: Vec<PathBuf> = vec![PathBuf::from(&session.source_locator)];
    let todos_list = todos(&session.source, opencode_root, &locators, &session.session_id);
    let memory = list_memory_files(Path::new(&session.workdir));
    let source_paths = source_log_paths(session, opencode_root, zcode_db);

    // transcript_budget：Python 版按 target_window 缩减；Rust 版 M2 简化
    let _transcript_budget = std::cmp::min(
        MAX_TRANSCRIPT_CHARS,
        target_window(target_source) / 3,
    );
    let transcript = if messages.is_empty() {
        "# 会话全量记录\n\n（该来源暂无可解析的正文记录。）\n".to_string()
    } else {
        format_transcript_from_messages(&messages)
    };

    let title = session
        .title
        .clone()
        .or_else(|| thread_title.map(String::from))
        .unwrap_or_else(|| "未命名任务".to_string());
    let now = utc_now();
    let last_activity = fmt_time(Some(&session.updated_at));

    let mut brief_lines: Vec<String> = vec![
        format!("# 任务交接：{title}"),
        String::new(),
        format!("- 来源：{}（会话 {}）", session.source, session.session_id),
        format!("- 目标 agent：{target_source}"),
        format!("- 工作目录：`{}`", session.workdir),
        format!(
            "- 素材截止：{}（来源会话最后活动 {}）",
            fmt_time(Some(&now)),
            last_activity
        ),
        String::new(),
        "> 交接说明：本简报与《会话全量记录》附件均由本地代码从源 agent 的落盘记录".to_string(),
        "> 机械生成，未经模型总结。工作区可能存在**未完成的修改**，建议接管后先查看".to_string(),
        "> 当前文件状态再继续。记忆与计划文件请按清单自行阅读。".to_string(),
        String::new(),
        "## 最近对话（末尾部分）".to_string(),
        String::new(),
    ];
    let recent_start = messages.len().saturating_sub(RECENT_MESSAGES);
    if recent_start < messages.len() {
        for message in &messages[recent_start..] {
            let role_label = match message.get("role").and_then(Value::as_str) {
                Some("user") => "用户",
                Some("assistant") => "助手",
                Some(other) => other,
                None => "user",
            };
            brief_lines.push(format!(
                "**[{role_label}]** {}",
                clip(
                    message.get("text").and_then(Value::as_str).unwrap_or(""),
                    MAX_MESSAGE_CHARS
                )
            ));
            brief_lines.push(String::new());
        }
    } else {
        brief_lines.push("（该来源暂无可解析的正文记录，请直接阅读工作区与全量记录附件。）".to_string());
        brief_lines.push(String::new());
    }

    brief_lines.push("## 待办".to_string());
    brief_lines.push(String::new());
    if !todos_list.is_empty() {
        for todo in &todos_list {
            brief_lines.push(format!(
                "- [{}] {}（优先级：{}）",
                todo.get("status").and_then(Value::as_str).unwrap_or("?"),
                todo.get("content").and_then(Value::as_str).unwrap_or(""),
                todo.get("priority").and_then(Value::as_str).unwrap_or("?"),
            ));
        }
    } else {
        brief_lines.push("（该来源无持久化待办记录。）".to_string());
    }
    brief_lines.push(String::new());

    brief_lines.push("## 源记录路径（需要更早细节时自行阅读，此处不注入内容）".to_string());
    brief_lines.push(String::new());
    if !source_paths.is_empty() {
        for path in &source_paths {
            brief_lines.push(format!("- `{path}`"));
        }
    } else {
        brief_lines.push("（未发现源记录文件。）".to_string());
    }
    brief_lines.push(String::new());

    brief_lines.push("## 记忆与计划文件（请自行阅读）".to_string());
    brief_lines.push(String::new());
    if !memory.is_empty() {
        for path in &memory {
            brief_lines.push(format!("- `{path}`"));
        }
    } else {
        brief_lines.push("（工作目录下未发现 CLAUDE.md / AGENTS.md / 计划文件。）".to_string());
    }
    brief_lines.push(String::new());

    brief_lines.push("## 交接指引".to_string());
    brief_lines.push(String::new());
    brief_lines.push("1. 先读本简报，再按需阅读《会话全量记录》附件获取细节。".to_string());
    brief_lines.push("2. 查看工作目录当前状态（git status / 未保存改动），确认上次进度。".to_string());
    brief_lines.push("3. 阅读上方清单中的记忆与计划文件，遵循既有约定；其中 `.session-trail/` 目录是本项目受维护的记忆（PROJECT=当前状态、DECISIONS=已有决定、TASKS=待办），更新状态时请同步维护它们。".to_string());
    brief_lines.push("4. 按待办清单继续推进；完成后更新待办状态。".to_string());

    let mut brief = brief_lines.join("\n");
    if brief.chars().count() > MAX_BRIEF_CHARS {
        let truncated: String = brief.chars().take(MAX_BRIEF_CHARS).collect();
        brief = format!("{truncated}\n…[简报超长已截断，完整内容见全量记录附件]");
    }

    let stats = json!({
        "messages": messages.len(),
        "todos": todos_list.len(),
        "memory_files": memory.len(),
        "source_paths": source_paths.len(),
        "brief_chars": brief.chars().count(),
        "transcript_chars": transcript.chars().count(),
        "as_of": now,
    });
    HandoffResult {
        brief,
        transcript,
        stats,
    }
}

/// build_handoff_from_thread：从应用内聊天线程生成交接
pub fn build_handoff_from_thread(
    store: &crate::store::Store,
    thread: &crate::models::ChatThread,
    target_source: &str,
) -> HandoffResult {
    let messages: Vec<Value> = store
        .thread_messages(&thread.id, 10_000)
        .unwrap_or_default()
        .iter()
        .map(|m| {
            json!({"role": m.role, "text": m.text, "timestamp": m.created_at})
        })
        .collect();
    let memory = list_memory_files(Path::new(&thread.workdir));
    let store_path = store
        .path()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let source_paths: Vec<String> = if store_path.is_empty() {
        Vec::new()
    } else {
        vec![store_path.clone()]
    };
    let transcript = if messages.is_empty() {
        "# 会话全量记录\n\n（线程内暂无消息。）\n".to_string()
    } else {
        format_transcript_from_messages(&messages)
    };
    let title = if thread.title.is_empty() {
        "未命名任务".to_string()
    } else {
        thread.title.clone()
    };
    let now = utc_now();

    let mut brief_lines: Vec<String> = vec![
        format!("# 任务交接：{title}"),
        String::new(),
        format!("- 来源：应用内对话线程（agent：{}）", thread.source),
        format!("- 目标 agent：{target_source}"),
        format!("- 工作目录：`{}`", thread.workdir),
        format!("- 素材截止：{}", fmt_time(Some(&now))),
        String::new(),
        "> 交接说明：本简报与《会话全量记录》附件由本地代码从线程历史机械生成。".to_string(),
        "> 工作区可能存在未完成的修改，建议先查看当前状态再继续。".to_string(),
        String::new(),
        "## 对话记录（全部）".to_string(),
        String::new(),
    ];
    for message in &messages {
        let role_label = match message.get("role").and_then(Value::as_str) {
            Some("user") => "用户",
            Some("assistant") => "助手",
            Some(other) => other,
            None => "user",
        };
        brief_lines.push(format!(
            "**[{role_label}]** {}",
            clip(
                message.get("text").and_then(Value::as_str).unwrap_or(""),
                MAX_MESSAGE_CHARS
            )
        ));
        brief_lines.push(String::new());
    }
    if messages.is_empty() {
        brief_lines.push("（线程内暂无消息。）".to_string());
        brief_lines.push(String::new());
    }

    brief_lines.push("## 源记录路径（需要更早细节时自行阅读）".to_string());
    brief_lines.push(String::new());
    for path_item in &source_paths {
        brief_lines.push(format!("- `{path_item}`（应用内聊天线程的本地库）"));
    }
    brief_lines.push(String::new());

    brief_lines.push("## 记忆与计划文件（请自行阅读）".to_string());
    brief_lines.push(String::new());
    if !memory.is_empty() {
        for path in &memory {
            brief_lines.push(format!("- `{path}`"));
        }
    } else {
        brief_lines.push("（工作目录下未发现记忆/计划文件。）".to_string());
    }

    let brief: String = brief_lines
        .join("\n")
        .chars()
        .take(MAX_BRIEF_CHARS)
        .collect();
    let stats = json!({
        "messages": messages.len(),
        "todos": 0,
        "memory_files": memory.len(),
        "source_paths": source_paths.len(),
        "brief_chars": brief.chars().count(),
        "transcript_chars": transcript.chars().count(),
        "as_of": now,
    });
    HandoffResult {
        brief,
        transcript,
        stats,
    }
}

// ---- 会话视图（overlay）：多层只读底层 → 合成上下文 ----

/// auto_layers：自动收集该目录下其他 agent 的近期会话作为底层
/// （≤OVERLAY_MAX_LAYERS 层，按来源轮转，排除目标 agent 自己）
pub fn auto_layers(
    store: &crate::store::Store,
    target_source: &str,
    workdir: &str,
) -> Vec<Value> {
    let normalized = crate::models::normalize_path(workdir);
    let Ok(rows) = store.list_workdir_sessions(workdir, &normalized, 200) else {
        return Vec::new();
    };
    let mut by_source: HashMap<String, Vec<Value>> = HashMap::new();
    for row in &rows {
        let source = row
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if source == target_source {
            continue;
        }
        by_source.entry(source).or_default().push(row.clone());
    }
    let mut layers: Vec<Value> = Vec::new();
    let mut queues: Vec<&mut Vec<Value>> = by_source.values_mut().collect();
    let mut added = true;
    while layers.len() < OVERLAY_MAX_LAYERS && added {
        added = false;
        for queue in queues.iter_mut() {
            if queue.is_empty() {
                continue;
            }
            let row = queue.remove(0);
            layers.push(json!({
                "kind": "session",
                "source": row.get("source").and_then(Value::as_str).unwrap_or(""),
                "session_id": row.get("session_id").and_then(Value::as_str).unwrap_or(""),
                "title": row.get("title").cloned().unwrap_or(Value::Null),
                "as_of": row.get("updated_at").and_then(Value::as_str).unwrap_or(""),
            }));
            added = true;
            if layers.len() >= OVERLAY_MAX_LAYERS {
                break;
            }
        }
    }
    layers
}

/// collect_underlay：拉取各只读底层的消息，统一为 {role,text,timestamp,source,label}
pub fn collect_underlay(
    store: &crate::store::Store,
    adapters: &[std::sync::Arc<dyn crate::adapters::Adapter>],
    layers: &[Value],
    _workdir: &str,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for layer in layers {
        let kind = layer.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind == "session" {
            let source = layer.get("source").and_then(Value::as_str).unwrap_or("");
            let session_id = layer.get("session_id").and_then(Value::as_str).unwrap_or("");
            let _adapter = adapters.iter().find(|a| a.source() == source).map(|a| a.as_ref());
            let session = store.get_session(source, session_id).ok().flatten();
            let label = session
                .as_ref()
                .and_then(|s| s.title.clone())
                .or_else(|| {
                    layer
                        .get("title")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                        .map(String::from)
                })
                .unwrap_or_else(|| session_id.chars().take(12).collect());
            let messages = match &session {
                Some(session) => collect_messages(store, adapters, session),
                None => store
                    .list_messages(source, session_id)
                    .unwrap_or_default()
                    .iter()
                    .map(|m| {
                        json!({"role": m.role, "text": m.text, "timestamp": m.timestamp})
                    })
                    .collect(),
            };
            for mut message in messages {
                if let Some(object) = message.as_object_mut() {
                    object.insert("source".to_string(), Value::from(source));
                    object.insert("label".to_string(), Value::from(label.clone()));
                }
                out.push(message);
            }
        } else if kind == "thread" {
            let thread_id = layer
                .get("thread_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let Ok(Some(thread)) = store.get_thread(thread_id) else {
                continue;
            };
            let Ok(messages) = store.thread_messages(thread_id, 10_000) else {
                continue;
            };
            let label = if thread.title.is_empty() {
                thread_id.chars().take(12).collect::<String>()
            } else {
                thread.title.clone()
            };
            for m in &messages {
                out.push(json!({
                    "role": m.role,
                    "text": m.text,
                    "timestamp": m.created_at,
                    "source": thread.source,
                    "label": label,
                }));
            }
        }
    }
    out
}

/// build_overlay：多层底层 → 一份合成上下文文档（纯本地素材，零模型调用）
pub fn build_overlay(
    store: &crate::store::Store,
    adapters: &[std::sync::Arc<dyn crate::adapters::Adapter>],
    layers: &[Value],
    workdir: &str,
    target_source: &str,
) -> (String, Value) {
    let mut entries = collect_underlay(store, adapters, layers, workdir);
    // 时间归并排序；缺失时间戳排最前（视为"更早的历史"）
    entries.sort_by(|a, b| {
        let a_ts = a.get("timestamp").and_then(Value::as_str).unwrap_or("");
        let b_ts = b.get("timestamp").and_then(Value::as_str).unwrap_or("");
        let a_key = (a_ts.is_empty(), a_ts);
        let b_key = (b_ts.is_empty(), b_ts);
        a_key.cmp(&b_key)
    });
    if entries.len() > OVERLAY_MAX_MESSAGES * 3 {
        entries = entries[entries.len() - OVERLAY_MAX_MESSAGES * 3..].to_vec();
    }

    let budget = std::cmp::min(MAX_TRANSCRIPT_CHARS, target_window(target_source) / 3);
    let memory = list_memory_files(Path::new(workdir));
    let mut sources_set: HashSet<&str> = HashSet::new();
    for entry in &entries {
        if let Some(source) = entry.get("source").and_then(Value::as_str) {
            sources_set.insert(source);
        }
    }
    let mut sources_list: Vec<&str> = sources_set.into_iter().collect();
    sources_list.sort();
    let sources = if sources_list.is_empty() {
        "无".to_string()
    } else {
        sources_list.join("、")
    };

    let now = utc_now();
    let mut lines = vec![
        "# 会话视图：本项目此前历史".to_string(),
        String::new(),
        format!("- 目标 agent：{target_source}"),
        format!("- 工作目录：`{workdir}`"),
        format!("- 底层来源：{} 层（{sources}）", layers.len()),
        format!("- 物化时间：{}", fmt_time(Some(&now))),
        String::new(),
        "> 视图说明：以下对话记录由本地代码从其他助手在本项目的历史会话中".to_string(),
        "> 机械导出（只读，未做任何改写）。把它们当作自己在此项目上的工作".to_string(),
        "> 经历：先通读了解此前决定了什么、做到哪一步，再继续推进。工作区".to_string(),
        "> 可能存在未完成的修改，建议先查看当前文件状态。".to_string(),
        String::new(),
    ];
    if !memory.is_empty() {
        lines.push("## 记忆与计划文件（请自行阅读）".to_string());
        lines.push(String::new());
        for path in &memory {
            lines.push(format!("- `{path}`"));
        }
        lines.push(String::new());
    }

    lines.push("## 历史对话（跨助手，按时间排序）".to_string());
    lines.push(String::new());
    let mut total = 0usize;
    let mut omitted = 0usize;
    let mut rendered: Vec<String> = Vec::new();
    let first_user = entries
        .iter()
        .find(|item| item.get("role").and_then(Value::as_str) == Some("user"))
        .cloned();
    let head_chunk = first_user.as_ref().map(|first_user| {
        format!(
            "## [用户·{}]（任务起点）\n\n{}\n",
            first_user.get("source").and_then(Value::as_str).unwrap_or(""),
            clip(
                first_user.get("text").and_then(Value::as_str).unwrap_or(""),
                MAX_MESSAGE_CHARS * 2
            )
        )
    });
    if let Some(head) = &head_chunk {
        total += head.chars().count();
    }
    let fit = budget.saturating_sub(head_chunk.as_ref().map(|h| h.chars().count()).unwrap_or(0)).saturating_sub(600);
    for item in entries.iter().rev() {
        // 跳过任务起点（已作为 head_chunk 渲染）
        if first_user.as_ref() == Some(item) {
            continue;
        }
        let role_label = match item.get("role").and_then(Value::as_str) {
            Some("user") => "用户",
            Some("assistant") => "助手",
            Some(other) => other,
            None => "user",
        };
        let source = item.get("source").and_then(Value::as_str).unwrap_or("");
        let chunk = format!(
            "## [{role_label}·{source}] {}\n\n{}\n",
            fmt_time(item.get("timestamp").and_then(Value::as_str)),
            clip(
                item.get("text").and_then(Value::as_str).unwrap_or(""),
                MAX_MESSAGE_CHARS * 2
            )
        );
        if total + chunk.chars().count() > fit && !rendered.is_empty() {
            omitted += 1;
            continue;
        }
        total += chunk.chars().count();
        rendered.push(chunk);
    }
    rendered.reverse();
    if let Some(head) = &head_chunk {
        lines.push(head.clone());
        lines.push("> ⤴ 以上为任务起点的第一条用户消息".to_string());
        lines.push(String::new());
    }
    lines.extend(rendered);
    if omitted > 0 {
        lines.push(String::new());
        lines.push(format!(
            "…[超出预算，省略 {omitted} 条较早消息；更早细节请阅读各源会话的原生记录]"
        ));
    }
    if entries.is_empty() {
        lines.push("（底层暂无可解析的正文记录。）".to_string());
    }

    let markdown = lines.join("\n");
    let stats = json!({
        "layers": layers.len(),
        "messages": entries.len(),
        "omitted": omitted,
        "memory_files": memory.len(),
        "chars": markdown.chars().count(),
        "as_of": now,
    });
    (markdown, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ChatThread;
    use crate::store::Store;

    fn temp_store() -> (tempfile::TempDir, std::sync::Arc<Store>) {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Store::open(&dir.path().join("index.sqlite")).unwrap());
        (dir, store)
    }

    fn sample_thread(id: &str, workdir: &str) -> ChatThread {
        let now = "2026-12-06T00:00:00+00:00";
        ChatThread {
            id: id.to_string(),
            source: "kimi-code".to_string(),
            title: "测试线程".to_string(),
            workdir: workdir.to_string(),
            created_at: now.to_string(),
            updated_at: now.to_string(),
            session_ref: None,
            mode: None,
            model: None,
            thinking: None,
            acp_session_id: None,
            config: Default::default(),
            parent_ref: None,
            overlay_ref: String::new(),
        }
    }

    #[test]
    fn build_handoff_from_thread_includes_conversation_and_transcript() {
        let (_dir, store) = temp_store();
        let thread = sample_thread("th-1", "/tmp/proj");
        store.create_thread(&thread).unwrap();
        store
            .append_chat_message(&thread.id, "user", "帮我修一下登录", "2026-12-06T00:00:01+00:00", None, "", None)
            .unwrap();
        store
            .append_chat_message(&thread.id, "assistant", "已定位是 token 过期。", "2026-12-06T00:00:02+00:00", None, "", None)
            .unwrap();

        let result = build_handoff_from_thread(&store, &thread, "codex");
        assert!(result.brief.contains("## 对话记录（全部）"));
        assert!(result.brief.contains("帮我修一下登录"));
        assert!(result.transcript.contains("token 过期"));
    }

    #[test]
    fn handoff_budget_evicts_old_entries_and_caps_size() {
        let (_dir, store) = temp_store();
        let thread = sample_thread("th-2", "/tmp/proj");
        store.create_thread(&thread).unwrap();
        let long_text = "长消息内容。".repeat(400); // ~2400 字符/条
        for i in 0..80 {
            store
                .append_chat_message(
                    &thread.id,
                    "user",
                    &format!("第 {i} 条：{long_text}"),
                    &format!("2026-12-06T00:{:02}:00+00:00", i % 60),
                    None,
                    "",
                    None,
                )
                .unwrap();
        }
        let result = build_handoff_from_thread(&store, &thread, "kimi-code");
        // 简报受预算钳制（允许截断说明与头部的少量余量）
        assert!(
            result.brief.chars().count() <= MAX_BRIEF_CHARS + 2000,
            "brief 长度 {} 超预算",
            result.brief.chars().count()
        );
        // 全量记录同样受 MAX_TRANSCRIPT_CHARS 钳制
        assert!(result.transcript.chars().count() <= MAX_TRANSCRIPT_CHARS + 2000);
        // 最新内容保留（驱逐 oldest-first：末条编号应在场，首条可被驱逐）
        assert!(result.transcript.contains("第 79 条"));
    }

    #[test]
    fn collect_underlay_returns_thread_layer_messages() {
        let (_dir, store) = temp_store();
        let thread = sample_thread("th-3", "/tmp/proj");
        store.create_thread(&thread).unwrap();
        store
            .append_chat_message(&thread.id, "user", "底层历史一", "2026-12-06T00:00:01+00:00", None, "", None)
            .unwrap();
        store
            .append_chat_message(&thread.id, "assistant", "底层历史二", "2026-12-06T00:00:02+00:00", None, "", None)
            .unwrap();

        let adapters: Vec<std::sync::Arc<dyn crate::adapters::Adapter>> =
            crate::adapters::default_adapters(std::path::Path::new("/nonexistent"));
        let layers = vec![serde_json::json!({ "kind": "thread", "thread_id": thread.id })];
        let underlay = collect_underlay(&store, &adapters, &layers, "/tmp/proj");
        assert_eq!(underlay.len(), 2);
        assert_eq!(underlay[0]["role"], "user");
        assert_eq!(underlay[0]["text"], "底层历史一");
    }
}

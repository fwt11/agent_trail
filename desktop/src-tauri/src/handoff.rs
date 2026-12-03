//! handoff.py 的 Rust 对应物（M2 子集）：跨 Agent 会话交接文档生成。
//!
//! 生成完全不走模型：素材来自本地落盘文件（content 缓存 / 各家事件流 /
//! todo 表 / 项目记忆文件）。M2 先交付 manager 依赖的 transcript 格式化
//! 与简报骨架；完整 build_handoff / overlay 见 build_* 系列函数。

use std::path::Path;

use serde_json::Value;

#[allow(dead_code)] // build_handoff M2-6 接入
pub const RECENT_MESSAGES: usize = 30;
pub const MAX_MESSAGE_CHARS: usize = 2000;
/// 字节预算（Orbital RECAP_CAP_BYTES 思路）：简报 60KB、全量记录 200KB
#[allow(dead_code)] // build_handoff M2-6 接入
pub const MAX_BRIEF_CHARS: usize = 60000;
pub const MAX_TRANSCRIPT_CHARS: usize = 200000;

fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let truncated: String = text.chars().take(limit).collect();
    format!("{truncated}…[截断]")
}

/// _fmt_time：ISO 字符串截取 "MM-DD HH:MM" 形态（细节在原文）。
fn fmt_time(value: Option<&str>) -> String {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return String::new();
    };
    // 2026-01-01T08:00:00+08:00 → 01-01 08:00
    let bytes = value.as_bytes();
    if bytes.len() >= 16 && bytes[4] == b'-' && bytes[7] == b'-' {
        if value.as_bytes().get(10) == Some(&b'T') || value.as_bytes().get(10) == Some(&b' ') {
            return format!("{} {}", &value[5..7], &value[11..16]);
        }
    }
    value.to_string()
}

#[allow(dead_code)]
pub struct TranscriptEntry<'a> {
    pub role: &'a str,
    pub text: &'a str,
    pub timestamp: Option<&'a str>,
}

/// chat.py 物化 thread-history 用的单条格式（handoff._format_transcript 的条目形态）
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
    // chat.py 的物化调用点传入已格式化的条目列表；这里按同样预算裁剪
    let total_chars: usize = rendered_entries.iter().map(|entry| entry.chars().count()).sum();
    if total_chars <= MAX_TRANSCRIPT_CHARS {
        let mut lines = vec!["# 会话全量记录".to_string(), String::new()];
        lines.extend(rendered_entries.iter().cloned());
        return lines.join("\n");
    }
    // 溢出：从最新往回装，保首条
    let mut kept: Vec<(usize, String)> = Vec::new();
    let mut total = 600; // 头部预留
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

/// transcript 消息数组版本（handoff.build_handoff 的正文通道）
#[allow(dead_code)] // build_handoff M2-6 接入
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

/// 简报的"最近对话"段（RECENT_MESSAGES 条；见 build_handoff）
#[allow(dead_code)] // build_handoff M2-6 接入
pub fn brief_recent_section(messages: &[Value]) -> String {
    let start = messages.len().saturating_sub(RECENT_MESSAGES);
    let mut sections: Vec<String> = Vec::new();
    for message in &messages[start..] {
        let role_label = match message.get("role").and_then(Value::as_str) {
            Some("user") => "用户",
            Some("assistant") => "助手",
            Some(other) => other,
            None => "user",
        };
        let stamp = fmt_time(message.get("timestamp").and_then(Value::as_str));
        sections.push(format!(
            "### [{role_label}] {stamp}\n\n{}\n",
            clip(
                message.get("text").and_then(Value::as_str).unwrap_or(""),
                MAX_MESSAGE_CHARS
            )
        ));
    }
    if sections.is_empty() {
        "## 最近对话（末尾部分）\n\n（该来源暂无可解析的正文记录。）\n".to_string()
    } else {
        format!("## 最近对话（末尾部分）\n\n{}", sections.join("\n"))
    }
}

/// 项目级记忆/计划文件清单（agent 自会读取，交接只列清单）
#[allow(dead_code)] // build_handoff M2-6 接入
pub fn list_memory_files(workdir: &Path) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in ["CLAUDE.md", "AGENTS.md", "KIMI.md"] {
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

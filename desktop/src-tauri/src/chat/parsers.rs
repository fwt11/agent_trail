//! adapters/chat_parsers.py 的 Rust 对应物：
//! 无头驱动各 Agent CLI 的聊天后端——argv 构造 + stdout 行解析。
//!
//! 每种 CLI 一行一个 JSON 事件（或纯文本行），统一转成 ChatEvent。
//! 解析必须防御式：未知行、未知字段一律忽略，绝不抛异常打断会话流。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

/// 有状态/无状态行解析器统一接口（每回合独立实例）。
pub trait LineParser: Send {
    fn parse(&mut self, raw: &str) -> Option<ChatEvent>;
    /// 被动捕获的额度事件（push-only：绝不主动探测）
    fn take_rate_limit_event(&mut self) -> Option<Value> {
        None
    }
}

/// models.ChatEvent（asdict 字段名对齐前端消费契约）
#[derive(Debug, Clone, serde::Serialize)]
pub struct ChatEvent {
    #[serde(rename = "type")]
    pub kind: String, // text | thought | tool | done | error | segment_end | config
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_ref: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replace: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delta: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Vec<Value>>,
}

impl ChatEvent {
    fn text(text: impl Into<String>, replace: bool, delta: bool) -> Self {
        ChatEvent {
            kind: "text".to_string(),
            text: text.into(),
            session_ref: None,
            replace,
            delta,
            tool: None,
            config: None,
        }
    }

    fn plain(text: impl Into<String>) -> Self {
        Self::text(text, false, false)
    }
}

// ---- 用户 PATH 探测（chat_parsers.user_path_dirs） ----

/// 从用户 shell 配置解析 PATH 声明（桌面会话拿不到用户 PATH 的兜底）。
/// 只提取赋值/追加行，绝不执行任何配置内容。
fn user_shell_path_dirs() -> Vec<String> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let mut fragments: Vec<String> = Vec::new();
    for rc_name in [".zshrc", ".bashrc", ".profile", ".bash_profile"] {
        let rc = home.join(rc_name);
        if !rc.is_file() {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&rc) else {
            continue;
        };
        for line in content.lines() {
            let stripped = line.trim();
            if stripped.starts_with('#') {
                continue;
            }
            let Some(value) = stripped
                .strip_prefix("export ")
                .or(Some(stripped))
                .and_then(|rest| rest.strip_prefix("PATH="))
            else {
                continue;
            };
            let value = value.trim_matches(|ch| ch == '"' || ch == '\'');
            let value = value.replace("${PATH}", "\0").replace("$PATH", "\0");
            for part in value.split(':') {
                let part = part.trim().trim_matches(|ch| ch == '"' || ch == '\'');
                if part.is_empty() || part == "\0" {
                    continue; // 原 PATH 的位置由当前进程 PATH 顶上
                }
                let expanded = shellexpand_part(part);
                if !expanded.is_empty() {
                    fragments.push(expanded);
                }
            }
        }
    }
    fragments
}

/// ~ 与常见环境变量的轻量展开（os.path.expanduser/expandvars 的常用子集）
fn shellexpand_part(part: &str) -> String {
    let mut result = part.to_string();
    if let Some(home) = dirs::home_dir() {
        if let Some(rest) = result.strip_prefix("~/") {
            // 展开后用平台分隔符，避免 Windows 上产生混合斜杠路径
            let rest = rest.replace('/', &std::path::MAIN_SEPARATOR.to_string());
            result = format!(
                "{}{}{}",
                home.to_string_lossy(),
                std::path::MAIN_SEPARATOR,
                rest
            );
        } else if result == "~" {
            result = home.to_string_lossy().into_owned();
        }
    }
    for (key, value) in std::env::vars() {
        let pattern = format!("${{{key}}}");
        if result.contains(&pattern) {
            result = result.replace(&pattern, &value);
        }
        let simple = format!("${key}");
        if result.contains(&simple) {
            result = result.replace(&simple, &value);
        }
    }
    result
}

static SHELL_PATH_CACHE: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// user_path_dirs：进程 PATH → 登录 shell `env` 求值（15s 超时，进程内缓存）
/// → shell 配置静态声明 → 固定目录。绝不执行配置内容之外的东西。
pub fn user_path_dirs() -> Vec<String> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let mut dirs: Vec<String> = Vec::new();
    let separator = if cfg!(windows) { ';' } else { ':' };
    for segment in std::env::var("PATH")
        .unwrap_or_default()
        .split(separator)
    {
        let segment = segment.trim();
        if !segment.is_empty() && !dirs.iter().any(|existing| existing == segment) {
            dirs.push(segment.to_string());
        }
    }
    {
        let mut cache = SHELL_PATH_CACHE.lock().unwrap();
        if cache.is_none() {
            // 登录交互 shell 的 env 输出（一次 ~0.5s；activate/hook 全部生效）
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
            let evaluated = std::process::Command::new(&shell)
                .args(["-l", "-i", "-c", "env"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
                .map(|text| {
                    text.lines()
                        .find_map(|line| line.strip_prefix("PATH="))
                        .map(|value| {
                            value
                                .split(':')
                                .map(str::trim)
                                .filter(|segment| !segment.is_empty())
                                .map(String::from)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            *cache = Some(evaluated);
        }
        for segment in cache.as_ref().expect("cache filled").clone() {
            if !segment.is_empty() && !dirs.iter().any(|existing| existing == &segment) {
                dirs.push(segment);
            }
        }
    }
    for segment in user_shell_path_dirs() {
        if !segment.is_empty() && !dirs.iter().any(|existing| existing == &segment) {
            dirs.push(segment);
        }
    }
    for suffix in [".local/bin", ".cargo/bin", ".npm-global/bin"] {
        let candidate = home.join(suffix);
        let text = candidate.to_string_lossy().into_owned();
        if !dirs.iter().any(|existing| existing == &text) {
            dirs.push(text);
        }
    }
    dirs
}

/// user_path_dirs 拼回 PATH 环境变量值（分隔符按平台：Windows `;`，其余 `:`）。
pub fn user_path_env() -> String {
    let separator = if cfg!(windows) { ";" } else { ":" };
    user_path_dirs().join(separator)
}

/// resolve_executable：进程 PATH → 登录 shell 求值 PATH → 配置声明 → 固定目录。
/// 目录支持 `~/` 前缀（extra_dirs 声明安装位置的形态）。
pub fn resolve_executable(name: &str, extra_dirs: &[String]) -> Option<String> {
    let mut search_dirs = user_path_dirs();
    search_dirs.extend(extra_dirs.iter().cloned());
    for directory in search_dirs {
        let directory = shellexpand_part(&directory);
        #[cfg(windows)]
        {
            // Windows 只认可被 CreateProcess 执行的形态。npm 全局 CLI 生成三个
            // shim（无扩展名 sh 脚本/.cmd/.ps1），无扩展名形态是 sh 脚本
            // （ERROR_BAD_EXE_FORMAT），必须跳过；.exe 优先于 .cmd/.bat。
            for suffix in ["exe", "cmd", "bat"] {
                let candidate = Path::new(&directory).join(format!("{name}.{suffix}"));
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
        }
        #[cfg(not(windows))]
        {
            let candidate = Path::new(&directory).join(name);
            if candidate.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if std::fs::metadata(&candidate)
                        .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
                        .unwrap_or(false)
                    {
                        return Some(candidate.to_string_lossy().into_owned());
                    }
                }
                #[cfg(not(unix))]
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

// ---- ChatBackend 注册表 ----

#[derive(Clone)]
pub struct ChatBackend {
    #[allow(dead_code)] // 图标/日志按 source 匹配
    pub source: &'static str,
    pub executable: &'static str,
    pub prompt_via: PromptVia,
    /// one-shot argv 模板（resume_ref 插入对应位置）
    pub argv_template: fn(Option<&str>) -> Vec<String>,
    /// PATH 之外的可能安装目录（桌面会话进程只有系统 PATH）
    pub extra_dirs: &'static [&'static str],
    /// spawn 时注入的环境变量（如 ZCODE_BIN 指向桌面 App 内置的 zcode.cjs）
    pub env_extra: fn() -> HashMap<String, String>,
    /// 原生 ACP 命令（None = 无原生 ACP）
    pub acp_command: Option<&'static [&'static str]>,
    /// 依赖环境的 ACP 命令构造（npx 桥/独立二进制），None 表示不可用则回退 one-shot
    pub acp_command_builder: fn() -> Option<Vec<String>>,
    /// 解析器工厂（有状态后端每回合独立实例）
    parser: fn() -> Box<dyn LineParser>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptVia {
    Stdin,
    Argv,
}

impl ChatBackend {
    pub fn resolve_executable(&self) -> Option<String> {
        let extra: Vec<String> = self.extra_dirs.iter().map(|dir| dir.to_string()).collect();
        resolve_executable(self.executable, &extra)
    }

    pub fn resolve_acp_command(&self) -> Option<Vec<String>> {
        let mut command = (self.acp_command_builder)()
            .or_else(|| self.acp_command.map(|parts| parts.iter().map(|part| part.to_string()).collect()))?;
        // Windows 的 CreateProcess 对裸名只补 .exe：.cmd/.bat 形态必须换成
        // 探测到的绝对路径才能 spawn（顺手消除托盘裸 PATH 的不确定性）。
        if cfg!(windows) && !command.is_empty() && !Path::new(&command[0]).is_absolute() {
            let extra: Vec<String> = self
                .extra_dirs
                .iter()
                .map(|dir| dir.to_string())
                .collect();
            if let Some(resolved) = resolve_executable(&command[0], &extra) {
                command[0] = resolved;
            }
        }
        Some(command)
    }

    pub fn create_parser(&self) -> Box<dyn LineParser> {
        (self.parser)()
    }

    pub fn build_argv(&self, resume_ref: Option<&str>) -> Vec<String> {
        (self.argv_template)(resume_ref)
    }
}

// ---- 行解析器 ----

fn json_dict(raw: &str) -> Option<Value> {
    let value = serde_json::from_str::<Value>(raw.trim()).ok()?;
    if value.is_object() {
        Some(value)
    } else {
        None
    }
}

fn blocks_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            let parts: Vec<&str> = blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .filter(|text| !text.is_empty())
                .collect();
            parts.join("\n")
        }
        _ => String::new(),
    }
}

/// claude 解析器：stream_event 行携带 token 级增量（真流式），assistant 行
/// 是完整消息（已发过增量时跳过，避免重复渲染），result 行带最终 session_id；
/// rate_limit_event 被动捕获供 quota 落盘。
#[derive(Default)]
pub struct ClaudeStreamParser {
    partial_pending: bool,
    pub rate_limit_event: Option<Value>,
}

impl LineParser for ClaudeStreamParser {
    fn take_rate_limit_event(&mut self) -> Option<Value> {
        self.rate_limit_event.take()
    }

    fn parse(&mut self, raw: &str) -> Option<ChatEvent> {
        let value = json_dict(raw)?;
        let kind = value.get("type").and_then(Value::as_str)?;
        match kind {
            "rate_limit_event" => {
                self.rate_limit_event = Some(value);
                None
            }
            "stream_event" => {
                let event = value.get("event")?;
                if event.get("type").and_then(Value::as_str) == Some("content_block_delta") {
                    let delta = event.get("delta")?;
                    if delta.get("type").and_then(Value::as_str) == Some("text_delta") {
                        let text = delta.get("text").and_then(Value::as_str)?;
                        if !text.is_empty() {
                            self.partial_pending = true;
                            return Some(ChatEvent::text(text, false, true));
                        }
                    }
                }
                None
            }
            "assistant" => {
                let message = value.get("message").filter(|message| message.is_object());
                let text = blocks_text(message.and_then(|message| message.get("content")));
                let had_partial = std::mem::take(&mut self.partial_pending);
                if !text.is_empty() && !had_partial {
                    return Some(ChatEvent::plain(text));
                }
                if had_partial {
                    // 一条消息的增量结束：通知分段（后续增量属于下一条消息）
                    return Some(ChatEvent {
                        kind: "segment_end".to_string(),
                        text: String::new(),
                        session_ref: None,
                        replace: false,
                        delta: false,
                        tool: None,
                        config: None,
                    });
                }
                None
            }
            "result" => {
                let session_ref = value
                    .get("session_id")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(String::from);
                if value.get("is_error").and_then(Value::as_bool).unwrap_or(false) {
                    return Some(ChatEvent {
                        kind: "error".to_string(),
                        text: value
                            .get("result")
                            .and_then(Value::as_str)
                            .unwrap_or("agent reported an error")
                            .to_string(),
                        session_ref,
                        replace: false,
                        delta: false,
                        tool: None,
                        config: None,
                    });
                }
                Some(ChatEvent {
                    kind: "done".to_string(),
                    text: value
                        .get("result")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    session_ref,
                    replace: false,
                    delta: false,
                    tool: None,
                    config: None,
                })
            }
            _ => None,
        }
    }
}

/// codex 解析器：item.updated 逐次给出"到目前为止"的完整文本（累积型），
/// 最终由 item.completed 收口；旧版用 item_type 字段。
#[derive(Default)]
pub struct CodexEventParser {
    saw_updates: bool,
}

impl LineParser for CodexEventParser {
    fn parse(&mut self, raw: &str) -> Option<ChatEvent> {
        let value = json_dict(raw)?;
        let kind = value.get("type").and_then(Value::as_str)?;
        match kind {
            "thread.started" => {
                let thread_id = value.get("thread_id").and_then(Value::as_str);
                Some(ChatEvent {
                    kind: "text".to_string(),
                    text: String::new(),
                    session_ref: thread_id.filter(|id| !id.is_empty()).map(String::from),
                    replace: false,
                    delta: false,
                    tool: None,
                    config: None,
                })
            }
            "item.updated" | "item.delta" | "item.completed" => {
                let item = value.get("item")?.as_object()?;
                // 新版用 "type" 字段（agent_message 直带 text），旧版用 "item_type"
                let item_kind = item
                    .get("item_type")
                    .or_else(|| item.get("type"))
                    .and_then(Value::as_str)?;
                if item_kind != "agent_message" {
                    return None;
                }
                let text = item.get("text").and_then(Value::as_str)?;
                if text.is_empty() {
                    return None;
                }
                if kind == "item.completed" {
                    // 流式增量已发过则整段替换，否则追加
                    Some(ChatEvent::text(text, self.saw_updates, false))
                } else {
                    self.saw_updates = true;
                    Some(ChatEvent::text(text, true, false))
                }
            }
            "turn.failed" | "error" => {
                let message = value
                    .get("message")
                    .or_else(|| value.get("error"))
                    .and_then(Value::as_str)
                    .unwrap_or("agent failed");
                Some(ChatEvent {
                    kind: "error".to_string(),
                    text: message.to_string(),
                    session_ref: None,
                    replace: false,
                    delta: false,
                    tool: None,
                    config: None,
                })
            }
            _ => None,
        }
    }
}

/// kimi 解析器：assistant content（字符串或块数组）+ meta resume_hint。
pub fn kimi_parse(raw: &str) -> Option<ChatEvent> {
    let value = json_dict(raw)?;
    let role = value.get("role").and_then(Value::as_str)?;
    if role == "assistant" {
        match value.get("content") {
            Some(Value::String(content)) if !content.is_empty() => {
                return Some(ChatEvent::plain(content.clone()));
            }
            Some(Value::Array(blocks)) => {
                let parts: Vec<&str> = blocks
                    .iter()
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .filter(|text| !text.is_empty())
                    .collect();
                if !parts.is_empty() {
                    return Some(ChatEvent::plain(parts.join("\n")));
                }
            }
            _ => {}
        }
        return None;
    }
    if role == "meta" && value.get("type").and_then(Value::as_str) == Some("session.resume_hint") {
        let session_id = value.get("session_id").and_then(Value::as_str);
        return Some(ChatEvent {
            kind: "text".to_string(),
            text: String::new(),
            session_ref: session_id.filter(|id| !id.is_empty()).map(String::from),
            replace: false,
            delta: false,
            tool: None,
            config: None,
        });
    }
    None
}

/// opencode 解析器：`opencode run` 输出纯文本流，逐行续写。
pub fn opencode_parse(raw: &str) -> Option<ChatEvent> {
    Some(ChatEvent::text(format!("{raw}\n"), false, true))
}

/// zcode one-shot：无 CLI（走 ACP 桥），行全部忽略。
pub fn zcode_parse(_raw: &str) -> Option<ChatEvent> {
    None
}

fn claude_parser_factory() -> Box<dyn LineParser> {
    Box::new(ClaudeStreamParser::default())
}

fn codex_parser_factory() -> Box<dyn LineParser> {
    Box::new(CodexEventParser::default())
}

struct StatelessParser(fn(&str) -> Option<ChatEvent>);

impl LineParser for StatelessParser {
    fn parse(&mut self, raw: &str) -> Option<ChatEvent> {
        (self.0)(raw)
    }
}

fn stateless(
    parse: fn(&str) -> Option<ChatEvent>,
) -> Box<dyn LineParser> {
    Box::new(StatelessParser(parse))
}

// ---- argv 模板 ----

fn claude_argv(resume_ref: Option<&str>) -> Vec<String> {
    let mut argv = svec(&[
        "claude",
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
    ]);
    if let Some(resume_ref) = resume_ref {
        argv.push("--resume".into());
        argv.push(resume_ref.into());
    }
    argv
}

fn codex_argv(resume_ref: Option<&str>) -> Vec<String> {
    // --skip-git-repo-check：非 git 目录（如临时目录）里 codex 直接拒绝运行
    let mut argv = svec(&["codex", "exec", "--skip-git-repo-check"]);
    if let Some(resume_ref) = resume_ref {
        argv.push("resume".into());
        argv.push(resume_ref.into());
    }
    argv.push("--json".into());
    argv
}

fn opencode_argv(resume_ref: Option<&str>) -> Vec<String> {
    let mut argv = svec(&["opencode", "run"]);
    if let Some(resume_ref) = resume_ref {
        argv.push("--session".into());
        argv.push(resume_ref.into());
    }
    argv
}

fn codebuddy_argv(resume_ref: Option<&str>) -> Vec<String> {
    let mut argv = svec(&["codebuddy"]);
    if let Some(resume_ref) = resume_ref {
        argv.push("--resume".into());
        argv.push(resume_ref.into());
    }
    argv.extend(svec(&["--output-format", "stream-json", "-p"]));
    argv
}

fn kimi_argv(resume_ref: Option<&str>) -> Vec<String> {
    // -p 是带值选项：放 argv 末尾，prompt 作为最后一个 argv 元素紧跟其后
    let mut argv = svec(&["kimi"]);
    if let Some(resume_ref) = resume_ref {
        argv.push("--session".into());
        argv.push(resume_ref.into());
    }
    argv.extend(svec(&["--output-format", "stream-json", "-p"]));
    argv
}

fn mcode_argv(resume_ref: Option<&str>) -> Vec<String> {
    let mut argv = svec(&["mcode", "exec", "--output-format", "stream-json"]);
    if let Some(resume_ref) = resume_ref {
        argv.push("--resume".into());
        argv.push(resume_ref.into());
    }
    argv
}

fn zcode_argv(_resume_ref: Option<&str>) -> Vec<String> {
    svec(&["zcode"])
}

fn svec(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

// ---- 环境注入 ----

fn no_env_extra() -> HashMap<String, String> {
    HashMap::new()
}

#[allow(dead_code)] // spawn 环境注入在 acp_env 统一处理
fn zcode_env_extra() -> HashMap<String, String> {
    zcode_bin_env().unwrap_or_default()
}

/// ZCode 桌面 App 不暴露 ACP 服务端，社区适配器 zcode-acp-server 驱动官方
/// 无头 harness `zcode app-server --stdio`（内置于桌面 App 的 zcode.cjs），
/// 经 ZCODE_BIN 找到它。
fn zcode_bin_env() -> Option<HashMap<String, String>> {
    if let Ok(override_path) = std::env::var("ZCODE_BIN") {
        if Path::new(&override_path).is_file() {
            return Some(HashMap::from([("ZCODE_BIN".to_string(), override_path)]));
        }
    }
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let mut candidates: Vec<PathBuf> = std::fs::read_dir("/tmp")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.starts_with(".mount_ZCode"))
                .unwrap_or(false)
        })
        .map(|mount| mount.join("resources/glm/zcode.cjs"))
        .collect();
    candidates.push(PathBuf::from("/opt/ZCode/resources/glm/zcode.cjs"));
    candidates.push(PathBuf::from("/usr/lib/zcode/glm/zcode.cjs"));
    candidates.push(home.join("Applications/ZCode/resources/glm/zcode.cjs"));
    candidates.push(home.join(".local/share/ZCode/resources/glm/zcode.cjs"));
    // Windows 桌面版安装位：%LOCALAPPDATA%\Programs\ZCode
    if let Some(local) = dirs::data_local_dir() {
        candidates.push(local.join("Programs/ZCode/resources/glm/zcode.cjs"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(HashMap::from([(
                "ZCODE_BIN".to_string(),
                candidate.to_string_lossy().into_owned(),
            )]));
        }
    }
    None
}

/// zcode ACP 通道：npx zcode-acp-server（需 Node）+ ZCODE_BIN 注入。
fn zcode_acp_command() -> Option<Vec<String>> {
    let _env = zcode_bin_env()?;
    let node = resolve_executable("node", &[])?;
    let parent = Path::new(&node).parent()?;
    // npx 与 node 同目录：Windows 的 npm shim 可执行形态是 npx.cmd
    let npx_path = if cfg!(windows) {
        parent.join("npx.cmd")
    } else {
        parent.join("npx")
    };
    if !npx_path.is_file() {
        return None;
    }
    Some(vec![
        npx_path.to_string_lossy().into_owned(),
        "-y".to_string(),
        "zcode-acp-server".to_string(),
    ])
}

fn claude_acp_command() -> Option<Vec<String>> {
    // 官方适配器 claude-agent-acp（Anthropic/Zed/JetBrains）：PATH 上存在即走 ACP
    resolve_executable("claude-agent-acp", &[]).map(|path| vec![path])
}

fn codex_acp_command() -> Option<Vec<String>> {
    // 二进制安装的 codex-acp 优先；否则 npx @agentclientprotocol/codex-acp
    if let Some(path) = resolve_executable("codex-acp", &[]) {
        return Some(vec![path]);
    }
    if resolve_executable("npx", &[]).is_some() && resolve_executable("codex", &[]).is_some() {
        return Some(svec(&["npx", "-y", "@agentclientprotocol/codex-acp"]));
    }
    None
}

macro_rules! backend {
    ($source:literal, $executable:literal, $prompt_via:expr, $argv:ident, $parser:ident,
     $extra:expr, $env_extra:ident, $acp:expr, $builder:ident) => {
        ChatBackend {
            source: $source,
            executable: $executable,
            prompt_via: $prompt_via,
            argv_template: $argv,
            extra_dirs: $extra,
            env_extra: $env_extra,
            acp_command: $acp,
            acp_command_builder: $builder,
            parser: $parser,
        }
    };
}

/// CHAT_BACKENDS（注册顺序与 Python 版一致）
pub fn chat_backends() -> HashMap<&'static str, ChatBackend> {
    HashMap::from([
        (
            "claude-code",
            backend!(
                "claude-code", "claude", PromptVia::Stdin, claude_argv, claude_parser_factory,
                &[], no_env_extra, None, claude_acp_command
            ),
        ),
        (
            "codex",
            backend!(
                "codex", "codex", PromptVia::Argv, codex_argv, codex_parser_factory,
                &[], no_env_extra, None, codex_acp_command
            ),
        ),
        (
            "opencode",
            backend!(
                "opencode", "opencode", PromptVia::Argv, opencode_argv, stateless_opencode,
                &["~/.local/share/opencode/bin", "/opt/OpenCode/resources", "/usr/local/bin"],
                no_env_extra, Some(&["opencode", "acp"]), no_builder
            ),
        ),
        (
            "kimi-code",
            backend!(
                "kimi-code", "kimi", PromptVia::Argv, kimi_argv, stateless_kimi,
                &["~/.kimi-code/bin"], no_env_extra, Some(&["kimi", "acp"]), no_builder
            ),
        ),
        (
            "minimax-code",
            backend!(
                "minimax-code", "mcode", PromptVia::Argv, mcode_argv, codex_parser_factory,
                &[], no_env_extra, Some(&["mcode", "acp"]), no_builder
            ),
        ),
        (
            "codebuddy",
            backend!(
                "codebuddy", "codebuddy", PromptVia::Argv, codebuddy_argv, claude_parser_factory,
                &[], no_env_extra, Some(&["codebuddy", "--acp"]), no_builder
            ),
        ),
        (
            "zcode",
            backend!(
                "zcode", "zcode", PromptVia::Argv, zcode_argv, stateless_zcode,
                &[], zcode_env_extra, None, zcode_acp_command
            ),
        ),
    ])
}

fn stateless_opencode() -> Box<dyn LineParser> {
    stateless(opencode_parse)
}

fn stateless_kimi() -> Box<dyn LineParser> {
    stateless(kimi_parse)
}

fn stateless_zcode() -> Box<dyn LineParser> {
    stateless(zcode_parse)
}

fn no_builder() -> Option<Vec<String>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// extra_dirs 支持 `~/` 前缀（kimi/opencode 安装目录声明形态），
    /// 否则按进程 CWD 相对解析永远探不到。
    #[test]
    fn resolve_executable_expands_home_in_extra_dirs() {
        let home = dirs::home_dir().expect("home dir");
        let probe_dir = home.join(".session-trail-resolve-probe");
        std::fs::create_dir_all(&probe_dir).unwrap();
        let name = "st-probe-cli";
        let file_name = if cfg!(windows) {
            "st-probe-cli.cmd"
        } else {
            name
        };
        let script = probe_dir.join(file_name);
        std::fs::write(
            &script,
            if cfg!(windows) { "@echo off\r\n" } else { "#!/bin/sh\n" },
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let extra = vec!["~/.session-trail-resolve-probe".to_string()];
        let resolved = resolve_executable(name, &extra);
        let _ = std::fs::remove_dir_all(&probe_dir);
        assert_eq!(
            resolved.as_deref(),
            Some(script.to_string_lossy().as_ref()),
            "extra_dirs 的 ~ 前缀必须展开到 home"
        );
    }

    /// Windows：npm 全局 CLI 的无扩展名 shim 是 sh 脚本（CreateProcess 跑不了），
    /// 只认 .exe/.cmd/.bat，且 .exe 优先于 .cmd。
    #[cfg(windows)]
    #[test]
    fn resolve_executable_requires_spawnable_extension_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let extra = vec![dir.path().to_string_lossy().into_owned()];

        // 无扩展名 + .cmd 共存：命中 .cmd，绝不返回 sh shim
        std::fs::write(dir.path().join("st-shim"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("st-shim.cmd"), "@echo off\r\n").unwrap();
        let resolved = resolve_executable("st-shim", &extra).unwrap();
        assert!(resolved.ends_with("st-shim.cmd"), "{resolved:?}");

        // 出现 .exe 后优先于 .cmd
        std::fs::write(dir.path().join("st-shim.exe"), "").unwrap();
        let resolved = resolve_executable("st-shim", &extra).unwrap();
        assert!(resolved.ends_with("st-shim.exe"), "{resolved:?}");

        // 只有 sh shim：视为不存在（宁可置灰，不给一个必然 spawn 失败的绿药丸）
        let dir2 = tempfile::tempdir().unwrap();
        std::fs::write(dir2.path().join("st-shim2"), "#!/bin/sh\n").unwrap();
        let extra2 = vec![dir2.path().to_string_lossy().into_owned()];
        assert!(resolve_executable("st-shim2", &extra2).is_none());
    }
}

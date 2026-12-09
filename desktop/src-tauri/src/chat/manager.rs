//! chat.py 的 Rust 对应物：应用内聊天总控。
//!
//! - ACP 通道（主路径）：一个线程对应一个 ACP 会话，真流式/思考流/工具
//!   步骤/模型与思考强度与模式切换/应用内多轮上下文/交互审批
//! - one-shot 通道（回退）：无头 `-p` 模式单轮驱动
//!
//! 安全模型（与 launcher.rs 同源）：argv 数组启动白名单可执行文件，
//! prompt 经 stdin 或单个 argv 元素直传，绝不经过 shell；并发任务上限 4；
//! one-shot 600s 墙钟超时；ACP 子进程独立进程组；空闲 10 分钟自动回收。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::sync::{oneshot, Notify};

use crate::chat::acp::{AcpClient, AcpError, AcpEvent};
use crate::chat::parsers::{chat_backends, resolve_executable, ChatBackend, PromptVia};
use crate::models::ChatThread;
use crate::store::Store;

pub const MAX_CONCURRENT_TASKS: usize = 4;
pub const MAX_USER_ATTACHMENTS: usize = 8;
pub const TASK_TIMEOUT_SECONDS: f64 = 1800.0; // 600→1800：真实任务（跑测试/构建）常超 10 分钟，卡死由用户主动取消
/// 交接润色（源 agent one-shot 写简报）的超时
pub const POLISH_TIMEOUT_SECONDS: u64 = 60;
pub const CANCEL_GRACE_SECONDS: f64 = 8.0;
pub const DEFAULT_MAX_PROMPT_CHARS: usize = 8000;
pub const TITLE_MAX_CHARS: usize = 60;
/// 系统自动注入的上下文附件文件名（与用户本轮附件区分，不滚雪球）
pub const SYSTEM_SEED_NAMES: &[&str] = &[
    "handoff.md",
    "transcript.md",
    "overlay-context.md",
    "thread-history.md",
];
/// 系统交接提示（起始页 handoff / 会话视图 / 换 Agent）的共同标记：
/// 这类提示只落库展示、不单独发模型，start_turn 并入 prompt 时靠它识别。
pub const HANDOFF_NOTE_MARK: &str = "请先阅读附件";
/// 已结束任务在注册表里保留一段时间：SSE 晚到也能重放（断线重连同理）
pub const TASK_RETENTION_SECONDS: f64 = 900.0;
pub const TASK_RETENTION_MAX: usize = 64;
/// ACP 会话空闲回收：线程 10 分钟无活动即关闭 agent 子进程
pub const ACP_IDLE_SECONDS: f64 = 600.0;
pub const ACP_REAP_INTERVAL: f64 = 60.0;
pub const APPROVAL_TIMEOUT_SECONDS: f64 = 300.0;
/// 内容流停滞巡检：回合进行中连续 N 秒无 session/update 即告警（日志）/提示（对话流）。
/// 权限请求、心跳等控制活动不算内容进展——2026-12-08 codebuddy 把更新攒着等权限
/// 解决才冲刷，断流 7 分钟而看门狗零告警（update_tick 被审批请求续期掩盖）。
pub const STALL_SWEEP_INTERVAL: u64 = 15;
pub const CONTENT_STALL_WARN_SECS: u64 = 60;
pub const CONTENT_STALL_HINT_SECS: u64 = 120;
/// 长会话治理：单线程消息超过该数量后打 compaction 触发点标记
pub const HISTORY_COMPACTION_THRESHOLD: usize = 200;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ChatError(pub String);

/// 审批待处理桌面通知钩子：(线程标题, 审批标题)。
/// runtime 装配真实桌面通知；测试注入记录桩（无 OS 依赖）。
pub type NotifyHook = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// 一个聊天回合的共享事件流：按游标重放，不消费元素（SSE 断线重连安全）。
pub struct Turn {
    pub task_id: String,
    pub thread_id: Mutex<String>,
    events: Mutex<Vec<Value>>,
    notify: Notify,
    finished: AtomicBool,
    finished_at: Mutex<Option<Instant>>,
    assistant_text: Mutex<Vec<String>>,
    thought_text: Mutex<Vec<String>>,
    blocks: Mutex<Vec<Value>>,
    cancel: AtomicBool,
    /// 本回合的 assistant 行 id（回合内增量 checkpoint 原地更新；None=尚未落过）
    persisted_row: Mutex<Option<i64>>,
    /// 上次落库时的内容指纹，缓冲未变时跳过 checkpoint
    persist_sig: Mutex<(usize, usize, usize)>,
}

pub type TurnHandle = Arc<Turn>;

impl Turn {
    pub fn new() -> TurnHandle {
        Arc::new(Turn {
            task_id: uuid::Uuid::new_v4().simple().to_string(),
            thread_id: Mutex::new(String::new()),
            events: Mutex::new(Vec::new()),
            notify: Notify::new(),
            finished: AtomicBool::new(false),
            finished_at: Mutex::new(None),
            assistant_text: Mutex::new(Vec::new()),
            thought_text: Mutex::new(Vec::new()),
            blocks: Mutex::new(Vec::new()),
            cancel: AtomicBool::new(false),
            persisted_row: Mutex::new(None),
            persist_sig: Mutex::new((0, 0, 0)),
        })
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// _record_block：按时间顺序记录 thought / tool（按 toolCallId 原地更新）/ text / system
    fn record_block(&self, event: &Value) {
        let kind = event.get("type").and_then(Value::as_str);
        match kind {
            Some("system") => {
                let text = event.get("text").and_then(Value::as_str).unwrap_or("");
                if text.is_empty() {
                    return;
                }
                self.blocks.lock().unwrap().push(json!({
                    "type": "system",
                    "code": event.get("code").cloned().unwrap_or(Value::Null),
                    "title": event.get("title").cloned().unwrap_or(Value::Null),
                    "text": text,
                }));
            }
            Some("thought") => {
                let chunk = event.get("text").and_then(Value::as_str).unwrap_or("");
                if chunk.is_empty() {
                    return;
                }
                self.thought_text.lock().unwrap().push(chunk.to_string());
                let mut blocks = self.blocks.lock().unwrap();
                if let Some(last) = blocks.last_mut() {
                    if last.get("type").and_then(Value::as_str) == Some("thought") {
                        let merged = format!(
                            "{}{chunk}",
                            last.get("text").and_then(Value::as_str).unwrap_or("")
                        );
                        last["text"] = Value::from(merged);
                        return;
                    }
                }
                blocks.push(json!({"type": "thought", "text": chunk}));
            }
            Some("tool") => {
                let Some(tool) = event.get("tool").filter(|tool| tool.is_object()) else {
                    return;
                };
                let call_id = tool
                    .get("toolCallId")
                    .map(|id| match id {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default();
                let mut blocks = self.blocks.lock().unwrap();
                let existing = blocks.iter_mut().find(|block| {
                    block.get("type").and_then(Value::as_str) == Some("tool")
                        && block
                            .get("toolCallId")
                            .map(|id| {
                                id.as_str() == Some(call_id.as_str())
                                    || id.to_string() == call_id
                            })
                            .unwrap_or(false)
                });
                if let Some(existing) = existing {
                    for field in ["title", "kind", "status"] {
                        if let Some(value) = tool.get(field).and_then(Value::as_str) {
                            if !value.is_empty() {
                                existing[field] = Value::from(value);
                            }
                        }
                    }
                } else {
                    blocks.push(json!({
                        "type": "tool",
                        "toolCallId": call_id,
                        "title": tool.get("title").and_then(Value::as_str).unwrap_or(""),
                        "kind": tool.get("kind").and_then(Value::as_str).unwrap_or(""),
                        "status": tool.get("status").and_then(Value::as_str).unwrap_or("pending"),
                    }));
                }
            }
            Some("text") => {
                let chunk = event.get("text").and_then(Value::as_str).unwrap_or("");
                if chunk.is_empty() {
                    return;
                }
                let replace = event.get("replace").and_then(Value::as_bool).unwrap_or(false);
                let delta = event.get("delta").and_then(Value::as_bool).unwrap_or(false);
                let mut blocks = self.blocks.lock().unwrap();
                if let Some(last) = blocks.last_mut() {
                    if last.get("type").and_then(Value::as_str) == Some("text") {
                        let merged = if replace {
                            chunk.to_string()
                        } else if delta {
                            format!(
                                "{}{chunk}",
                                last.get("text").and_then(Value::as_str).unwrap_or("")
                            )
                        } else {
                            format!(
                                "{}\n\n{chunk}",
                                last.get("text").and_then(Value::as_str).unwrap_or("")
                            )
                        };
                        last["text"] = Value::from(merged);
                        return;
                    }
                }
                blocks.push(json!({"type": "text", "text": chunk}));
            }
            _ => {}
        }
    }

    /// _emit：记录块 + 追加事件 + 唤醒 SSE 订阅者
    pub fn emit(&self, event: Value) {
        self.record_block(&event);
        self.events.lock().unwrap().push(event);
        self.notify.notify_waiters();
    }

    pub fn emit_text(&self, text: &str, replace: bool, delta: bool) {
        self.emit(json!({
            "type": "text",
            "text": text,
            "replace": replace,
            "delta": delta,
        }));
    }

    pub fn emit_error(&self, text: &str) {
        self.emit(json!({"type": "error", "text": text}));
    }

    pub fn emit_done(&self, extra: Option<Value>) {
        let mut event = json!({"type": "done"});
        if let Some(extra_object) = extra.as_ref().and_then(Value::as_object) {
            if let Some(map) = event.as_object_mut() {
                for (key, value) in extra_object {
                    map.insert(key.clone(), value.clone());
                }
            }
        }
        self.emit(event);
    }

    pub fn finish(&self) {
        *self.finished_at.lock().unwrap() = Some(Instant::now());
        self.finished.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    /// 事件快照（游标之后的部分）+ 是否已结束；SSE 按此重放。
    pub fn snapshot_from(&self, cursor: usize) -> (Vec<Value>, bool) {
        let events = self.events.lock().unwrap();
        (
            events.iter().skip(cursor).cloned().collect(),
            self.is_finished(),
        )
    }

    /// 等待新事件或结束；15s 超时返回（SSE 发 ping）。
    pub async fn wait(&self) {
        let notified = self.notify.notified();
        tokio::time::timeout(Duration::from_secs(15), notified).await.ok();
    }

    fn clear_buffers(&self) {
        self.assistant_text.lock().unwrap().clear();
        self.thought_text.lock().unwrap().clear();
        self.blocks.lock().unwrap().clear();
    }

    fn persist_assistant(
        &self,
        store: &Store,
        thread_id: &str,
        text: &str,
        thinking: &str,
        blocks: Option<&Vec<Value>>,
    ) {
        let _ = store.append_chat_message(
            thread_id,
            "assistant",
            text,
            &crate::store::utc_now(),
            None,
            thinking,
            blocks
                .filter(|blocks| !blocks.is_empty())
                .map(|blocks| Value::Array(blocks.clone()))
                .as_ref(),
        );
    }

    /// 把内容写进本回合的 assistant 行：已有 checkpoint 行则原地更新，否则新插入
    /// 并记住行 id。finalize=true 表示回合收束：内容定稿、created_at 修正为结束
    /// 时刻、落 duration_ms（checkpoint 首写的 created_at 是中途时间）。
    /// 返回是否落了库。
    pub fn persist_into(
        &self,
        store: &Store,
        thread_id: &str,
        text: &str,
        thinking: &str,
        blocks: Option<&Vec<Value>>,
        finalize: bool,
        duration_ms: Option<i64>,
    ) -> bool {
        let blocks_value = blocks
            .filter(|blocks| !blocks.is_empty())
            .map(|blocks| Value::Array(blocks.clone()));
        let empty = text.trim().is_empty()
            && thinking.trim().is_empty()
            && blocks_value
                .as_ref()
                .and_then(|value| value.as_array())
                .map(Vec::is_empty)
                .unwrap_or(true);
        let now = crate::store::utc_now();
        let mut row = self.persisted_row.lock().unwrap();
        match *row {
            Some(id) => {
                let ok = if finalize {
                    store
                        .finalize_chat_message(
                            id,
                            text,
                            thinking,
                            blocks_value.as_ref(),
                            &now,
                            duration_ms.unwrap_or(0),
                        )
                        .is_ok()
                } else {
                    store
                        .update_chat_message_content(id, text, thinking, blocks_value.as_ref())
                        .is_ok()
                };
                if ok {
                    true
                } else {
                    false
                }
            }
            None => {
                if empty {
                    return false;
                }
                match store.append_chat_message(
                    thread_id,
                    "assistant",
                    text,
                    &now,
                    None,
                    thinking,
                    blocks_value.as_ref(),
                ) {
                    Ok(id) => {
                        *row = Some(id);
                        if finalize {
                            let _ = store.finalize_chat_message(
                                id,
                                text,
                                thinking,
                                blocks_value.as_ref(),
                                &now,
                                duration_ms.unwrap_or(0),
                            );
                        }
                        true
                    }
                    Err(_) => false,
                }
            }
        }
    }

    /// 回合收束统一出口：把已缓冲内容写进本回合行（成功/错误/取消都要冲刷）。
    /// 返回是否落了库（缓冲为空且从未落过返回 false）。
    pub fn flush_persist(
        &self,
        store: &Store,
        thread_id: &str,
        finalize: bool,
        duration_ms: Option<i64>,
    ) -> bool {
        let text: String = self.assistant_text.lock().unwrap().join("");
        let thinking: String = self.thought_text.lock().unwrap().join("");
        let blocks_snapshot: Vec<Value> = self.blocks.lock().unwrap().clone();
        self.persist_into(
            store,
            thread_id,
            &text,
            &thinking,
            Some(&blocks_snapshot),
            finalize,
            duration_ms,
        )
    }

    /// 回合内增量 checkpoint（checkpoint 定时器每 5s 调一次）：缓冲有变化才写。
    /// 对齐各 agent CLI 的逐事件落盘习惯——应用中途退出最多丢一个周期。
    pub fn checkpoint_tick(&self, store: &Store, thread_id: &str) {
        if self.is_finished() {
            return;
        }
        let text: String = self.assistant_text.lock().unwrap().join("");
        let thinking: String = self.thought_text.lock().unwrap().join("");
        let blocks_len = self.blocks.lock().unwrap().len();
        let sig = (text.len(), thinking.len(), blocks_len);
        if *self.persist_sig.lock().unwrap() == sig && self.persisted_row.lock().unwrap().is_some() {
            return; // 内容没变化（如工具长时间静默执行中）
        }
        let blocks_snapshot: Vec<Value> = self.blocks.lock().unwrap().clone();
        if self.persist_into(store, thread_id, &text, &thinking, Some(&blocks_snapshot), false, None) {
            *self.persist_sig.lock().unwrap() = sig;
        }
    }

    /// 重试路径专用：已冲刷的旧尝试行与本回合脱钩，后续内容另起一行
    pub fn reset_persist_row(&self) {
        *self.persisted_row.lock().unwrap() = None;
        *self.persist_sig.lock().unwrap() = (0, 0, 0);
    }

    /// 回合异常收束：先冲刷已流式吐出的内容；缓冲为空时把错误文本落成一条
    /// 助手消息（对齐 Python/oneshot 的「所有路径结尾无条件 persist」语义）。
    fn settle_turn(
        turn: &TurnHandle,
        store: &Store,
        thread_id: &str,
        error_text: Option<&str>,
        duration_ms: Option<i64>,
    ) {
        if !turn.flush_persist(store, thread_id, true, duration_ms) {
            if let Some(text) = error_text.filter(|text| !text.trim().is_empty()) {
                turn.persist_into(store, thread_id, text, "", None, true, duration_ms);
            }
        }
    }
}

/// 审批等待通道：decide_approval 发送决策，等待方 300s 超时按取消处理。
struct ApprovalEntry {
    thread_id: String,
    sender: oneshot::Sender<Option<String>>,
}

/// 预建待复用会话（权限自动取消泵随预建任务存续；bind 复用后登记进注册表）
pub struct PendingSession {
    pub client: AcpClient,
    pub last_used: Instant,
}

pub struct ChatManager {
    self_weak: Mutex<std::sync::Weak<ChatManager>>,
    #[cfg(test)]
    pub test_acp_override: Mutex<Option<Vec<String>>>,
    pub store: Arc<Store>,
    pub uploads_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    #[allow(dead_code)] // M2-6 handoff 驱动项目记忆初始化时读取
    pub memory_enabled: bool,
    /// 单元测试置 false：stub 隔离环境里探测真实 agent 会串台
    #[allow(dead_code)]
    pub probe_configs: bool,
    turns: Mutex<HashMap<String, TurnHandle>>,
    starting_threads: Mutex<HashSet<String>>,
    acp_clients: Mutex<HashMap<String, (AcpClient, Instant)>>,
    thread_init_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    needs_history_recovery: Mutex<HashSet<String>>,
    approvals: Mutex<HashMap<String, ApprovalEntry>>,
    /// 每个来源最近一次会话的 configOptions（起始页 chips 数据源）
    config_cache: Mutex<HashMap<String, Vec<Value>>>,
    config_cache_path: PathBuf,
    /// 起始页选中 agent 即预建的 ACP 会话（cwd=home）
    pending_sessions: Mutex<HashMap<String, PendingSession>>,
    prefetching: Mutex<HashSet<String>>,
    /// 审批等待上限（默认 APPROVAL_TIMEOUT_SECONDS；测试注入短值）
    approval_timeout: Mutex<Duration>,
    /// 审批待处理桌面通知钩子（runtime 装配真实通知；测试注入记录桩）
    approval_notify: Mutex<Option<NotifyHook>>,
    /// 内容流停滞巡检状态：thread → (上次 content_tick, 上次变化时刻, 已告警档位)
    stall_state: Mutex<HashMap<String, (u64, Instant, u8)>>,
    /// 无活动回合时被丢弃的 session/update 计数（排障留痕，此前是裸 return 静默丢）
    dropped_updates: Mutex<HashMap<String, u64>>,
}

impl ChatManager {
    pub fn new(
        store: Arc<Store>,
        uploads_dir: Option<PathBuf>,
        memory_enabled: bool,
        probe_configs: bool,
    ) -> Arc<Self> {
        let data_dir = uploads_dir
            .as_ref()
            .and_then(|dir| dir.parent().map(Path::to_path_buf));
        let config_cache_path = data_dir
            .clone()
            .unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(".session-trail")
            })
            .join("config-cache.json");
        let manager = Arc::new(ChatManager {
            self_weak: Mutex::new(std::sync::Weak::new()),
            #[cfg(test)]
            test_acp_override: Mutex::new(None),
            store: store.clone(),
            uploads_dir,
            data_dir,
            memory_enabled,
            probe_configs,
            turns: Mutex::new(HashMap::new()),
            starting_threads: Mutex::new(HashSet::new()),
            acp_clients: Mutex::new(HashMap::new()),
            thread_init_locks: Mutex::new(HashMap::new()),
            needs_history_recovery: Mutex::new(HashSet::new()),
            approvals: Mutex::new(HashMap::new()),
            config_cache: Mutex::new(HashMap::new()),
            config_cache_path,
            pending_sessions: Mutex::new(HashMap::new()),
            prefetching: Mutex::new(HashSet::new()),
            approval_timeout: Mutex::new(Duration::from_secs_f64(APPROVAL_TIMEOUT_SECONDS)),
            approval_notify: Mutex::new(None),
            stall_state: Mutex::new(HashMap::new()),
            dropped_updates: Mutex::new(HashMap::new()),
        });
        *manager.self_weak.lock().unwrap() = Arc::downgrade(&manager);
        manager.load_config_cache();
        manager
    }

    /// 启动空闲回收循环 + 内容停滞巡检 + 配置预取（必须在 tokio runtime 上下文内调用一次）。
    pub fn start_background(&self) {
        {
            let manager = self.arc();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(ACP_REAP_INTERVAL as u64)).await;
                    manager.reap_idle_clients().await;
                }
            });
        }
        {
            let manager = self.arc();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(STALL_SWEEP_INTERVAL)).await;
                    manager.sweep_stream_stalls();
                }
            });
        }
        self.prefetch_all_configs();
    }

    /// 内容停滞巡检（每 STALL_SWEEP_INTERVAL 秒）：对每个「有 ACP 客户端且回合进行中」
    /// 的线程比较 content_tick。60s 无内容更新 → desktop.log 告警；120s → 对话流内
    /// 系统提示。控制活动（审批/心跳）不计入——那是这次断流不可见的根因。
    fn sweep_stream_stalls(&self) {
        let clients = self.acp_clients.lock().unwrap().clone();
        let mut state = self.stall_state.lock().unwrap();
        let mut live_threads: HashSet<String> = HashSet::new();
        for (thread_id, (client, _since)) in &clients {
            let Some(turn) = self.active_turn_for(thread_id) else {
                continue;
            };
            if turn.is_finished() {
                continue;
            }
            live_threads.insert(thread_id.clone());
            let tick = client.content_tick();
            let entry = state
                .entry(thread_id.clone())
                .or_insert((tick, Instant::now(), 0));
            if entry.0 != tick {
                *entry = (tick, Instant::now(), 0);
                continue;
            }
            let quiet_secs = entry.1.elapsed().as_secs();
            if quiet_secs >= CONTENT_STALL_HINT_SECS && entry.2 < 2 {
                entry.2 = 2;
                crate::logging::warn(&format!(
                    "chat stream stall: thread={thread_id} no session/update for {quiet_secs}s \
                     (turn alive; agent-side buffering suspected)"
                ));
                turn.emit(json!({
                    "type": "system",
                    "code": "stream_stall",
                    "n": quiet_secs,
                    "text": format!("已 {quiet_secs} 秒无流式更新，agent 可能仍在后台执行长任务。"),
                }));
            } else if quiet_secs >= CONTENT_STALL_WARN_SECS && entry.2 < 1 {
                entry.2 = 1;
                crate::logging::warn(&format!(
                    "chat stream stall warning: thread={thread_id} no session/update for {quiet_secs}s"
                ));
            }
        }
        // 已无进行中回合的线程清状态（下次新回合从零计时）
        state.retain(|thread_id, _| live_threads.contains(thread_id));
    }

    fn arc(&self) -> Arc<ChatManager> {
        self.self_weak
            .lock()
            .unwrap()
            .upgrade()
            .expect("ChatManager Arc dropped")
    }

    pub fn uploads_root(&self) -> PathBuf {
        self.uploads_dir.clone().unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".session-trail/chat_uploads")
        })
    }

    // ---- configOptions 磁盘缓存（切换 agent 时 chips 立即显示） ----

    fn load_config_cache(&self) {
        let Ok(raw) = std::fs::read_to_string(&self.config_cache_path) else {
            return;
        };
        let Ok(data) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        if let Some(object) = data.as_object() {
            let mut cache = self.config_cache.lock().unwrap();
            for (source, options) in object {
                if let Some(options) = options.as_array() {
                    cache.insert(source.clone(), options.clone());
                }
            }
        }
    }

    fn store_config_cache(&self, source: &str, options: Vec<Value>) {
        let mut cache = self.config_cache.lock().unwrap();
        cache.insert(source.to_string(), options);
        self.save_config_cache(&cache);
    }

    fn save_config_cache(&self, cache: &HashMap<String, Vec<Value>>) {
        if let Some(parent) = self.config_cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let data = serde_json::to_string(&cache).unwrap_or_default();
        let _ = std::fs::write(&self.config_cache_path, data);
    }

    // ---- 能力盘点 ----

    pub fn capabilities(&self) -> Vec<Value> {
        let backends = chat_backends();
        let mut capabilities: Vec<Value> = Vec::new();
        for source in [
            "claude-code",
            "codex",
            "opencode",
            "kimi-code",
            "minimax-code",
            "codebuddy",
            "zcode",
        ] {
            let Some(backend) = backends.get(source) else {
                continue;
            };
            capabilities.push(json!({
                "source": source,
                "executable": backend.executable,
                "available": backend.resolve_executable().is_some(),
                "acp": backend.resolve_acp_command().is_some(),
            }));
        }
        capabilities
    }

    fn backend(&self, source: &str) -> Result<ChatBackend, ChatError> {
        chat_backends()
            .remove(source)
            .ok_or_else(|| ChatError("chat unsupported for source".to_string()))
    }

    pub fn max_prompt_chars(&self, source: &str) -> usize {
        // 对齐 adapters.chat_support：claude 100k，其余 8000
        if source == "claude-code" {
            100_000
        } else {
            DEFAULT_MAX_PROMPT_CHARS
        }
    }

    pub fn source_config(&self, source: &str) -> Vec<Value> {
        self.config_cache
            .lock()
            .unwrap()
            .get(source)
            .cloned()
            .unwrap_or_default()
    }

    // ---- 线程管理 ----

    pub fn create_thread(
        &self,
        source: &str,
        workdir: Option<&str>,
        title: Option<&str>,
        config: &serde_json::Map<String, Value>,
        respect_quota: bool,
    ) -> Result<ChatThread, ChatError> {
        let backend = self.backend(source)?;
        if backend.resolve_executable().is_none() {
            return Err(ChatError("executable not found".to_string()));
        }
        if respect_quota && self.data_dir.is_some() {
            let data_dir = self.data_dir.as_ref().expect("data_dir");
            if crate::quota::prefer_not_limited(&[source], data_dir).is_none() {
                return Err(ChatError(format!("{source} is currently rate-limited")));
            }
        }
        let directory = match workdir {
            Some(workdir) => expand_user(workdir),
            None => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
        };
        if !directory.is_dir() {
            return Err(ChatError("workdir does not exist".to_string()));
        }
        let now = crate::store::utc_now();
        let title_text = (title.unwrap_or("")).trim().to_string();
        let truncated: String = title_text.chars().take(TITLE_MAX_CHARS).collect();
        let thread = ChatThread {
            id: uuid::Uuid::new_v4().simple().to_string(),
            source: source.to_string(),
            title: if truncated.is_empty() {
                "New chat".to_string()
            } else {
                truncated
            },
            workdir: directory.to_string_lossy().into_owned(),
            created_at: now.clone(),
            updated_at: now,
            session_ref: None,
            mode: None,
            model: None,
            thinking: None,
            acp_session_id: None,
            config: config.clone(),
            parent_ref: None,
            overlay_ref: String::new(),
        };
        self.store
            .create_thread(&thread)
            .map_err(|error| ChatError(error.to_string()))?;
        Ok(thread)
    }

    /// None=可见线程；Some(true)=只看隐藏（侧栏恢复面板用）
    pub fn list_threads(&self, hidden: Option<bool>) -> Result<Vec<ChatThread>, ChatError> {
        let result = if hidden == Some(true) {
            self.store.list_hidden_threads(100)
        } else {
            self.store.list_threads(100)
        };
        result.map_err(|error| ChatError(error.to_string()))
    }

    pub fn get_thread(&self, thread_id: &str) -> Result<ChatThread, ChatError> {
        self.store
            .get_thread(thread_id)
            .map_err(|error| ChatError(error.to_string()))?
            .ok_or_else(|| ChatError("thread not found".to_string()))
    }

    pub fn save_upload(
        &self,
        thread_id: &str,
        name: &str,
        data: &[u8],
    ) -> Result<PathBuf, ChatError> {
        // safe_name：非 [\w.\-\u4e00-\u9fff] 折叠为 "_"，截 120 字符
        let source_name = if name.is_empty() { "file" } else { name };
        let mut safe_name = String::new();
        for ch in source_name.chars() {
            let keep = ch.is_alphanumeric()
                || matches!(ch, '.' | '-' | '_')
                || ('\u{4e00}'..='\u{9fff}').contains(&ch);
            safe_name.push(if keep { ch } else { '_' });
            if safe_name.chars().count() >= 120 {
                break;
            }
        }
        let safe_name = if safe_name.is_empty() {
            "file".to_string()
        } else {
            safe_name
        };
        let directory = self.uploads_root().join(thread_id);
        std::fs::create_dir_all(&directory).map_err(|error| ChatError(error.to_string()))?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let short: String = id.chars().take(8).collect();
        let target = directory.join(format!("{short}-{safe_name}"));
        std::fs::write(&target, data).map_err(|error| ChatError(error.to_string()))?;
        Ok(target)
    }

    // ---- start_turn 编排 ----

    pub fn start_turn(
        &self,
        thread_id: &str,
        prompt: &str,
        attachments: &[Value],
    ) -> Result<String, ChatError> {
        let thread = self.get_thread(thread_id)?;
        let backend = self.backend(&thread.source)?;
        let executable = backend
            .resolve_executable()
            .ok_or_else(|| ChatError(format!("{} not found", backend.executable)))?;
        let prompt = prompt.trim();
        if prompt.is_empty() && attachments.is_empty() {
            return Err(ChatError("empty prompt".to_string()));
        }
        let max_chars = self.max_prompt_chars(&thread.source);
        if prompt.chars().count() > max_chars {
            return Err(ChatError(format!("prompt exceeds {max_chars} characters")));
        }
        // 附件统一为路径引用：kind=path（零拷贝）与 kind=upload（已落盘）
        // 在 agent 视角等价——都是本机可读的文件路径。
        let mut user_attachments: Vec<Value> = Vec::new();
        for att in attachments {
            let Some(path_value) = att
                .get("path")
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty())
            else {
                return Err(ChatError("invalid attachment path".to_string()));
            };
            let path_obj = expand_user(path_value);
            if !path_obj.is_file() {
                return Err(ChatError("attachment missing".to_string()));
            }
            let fallback = path_obj
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let display_name: String = att
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&fallback)
                .chars()
                .take(200)
                .collect();
            user_attachments.push(json!({
                "kind": att.get("kind").and_then(Value::as_str).unwrap_or("upload"),
                "name": display_name,
                "path": path_obj.to_string_lossy(),
                "mime": att.get("mime").and_then(Value::as_str).unwrap_or(""),
            }));
        }
        if user_attachments.len() > MAX_USER_ATTACHMENTS {
            return Err(ChatError("too many attachments".to_string()));
        }

        // 并发限流 + 同线程防重入 + 清理已过期任务（写库前原子占位）
        {
            let mut turns = self.turns.lock().unwrap();
            prune_locked(&mut turns);
            let active = turns.values().filter(|turn| !turn.is_finished()).count();
            let starting = self.starting_threads.lock().unwrap();
            let thread_busy = turns.values().any(|turn| {
                !turn.is_finished() && turn.thread_id.lock().unwrap().as_str() == thread_id
            });
            if starting.contains(thread_id) || thread_busy {
                return Err(ChatError("thread already running".to_string()));
            }
            if active + starting.len() >= MAX_CONCURRENT_TASKS {
                return Err(ChatError("too many running chats".to_string()));
            }
        }
        self.starting_threads
            .lock()
            .unwrap()
            .insert(thread_id.to_string());

        let result = self.begin_turn(&thread, &backend, executable, prompt, user_attachments);
        if result.is_err() {
            self.starting_threads.lock().unwrap().remove(thread_id);
        }
        result
    }

    fn begin_turn(
        &self,
        thread: &ChatThread,
        backend: &ChatBackend,
        executable: String,
        prompt: &str,
        user_attachments: Vec<Value>,
    ) -> Result<String, ChatError> {
        let thread_id = thread.id.clone();
        // 区分「用户本轮附件」与「系统上下文种子附件」：
        // - chat_messages 只保存用户本轮附件，避免旧附件滚雪球；
        // - 仅当无已建立会话（首启 / 交接首轮 / 视图首轮 / 换 Agent 首轮）时
        //   并入系统种子附件（handoff.md / transcript.md / overlay-context.md /
        //   thread-history.md）。
        let mut prompt_attachments = user_attachments.clone();
        let mut handoff_notes: Vec<String> = Vec::new();
        if thread.acp_session_id.is_none() && thread.session_ref.is_none() {
            let existing = self
                .store
                .thread_messages(thread_id.as_str(), 10_000)
                .map_err(|error| ChatError(error.to_string()))?;
            let seed_msgs: Vec<&crate::models::ChatMessage> = existing
                .iter()
                .filter(|message| {
                    message.role == "user"
                        && !message.attachments.is_empty()
                        && message.attachments.iter().all(|att| {
                            att.get("name")
                                .and_then(Value::as_str)
                                .map(|name| SYSTEM_SEED_NAMES.contains(&name))
                                .unwrap_or(false)
                        })
                })
                .collect();
            // 交接提示语（“你刚接手本线程…请先阅读附件 thread-history.md…”）
            // 只落库、不随回合发出——agent 实际只收到用户的下一句话便以为
            // 对话从零开始。这里把全部提示语并入本回合 prompt。
            for seed in &seed_msgs {
                if seed.text.contains(HANDOFF_NOTE_MARK)
                    && !handoff_notes.contains(&seed.text)
                {
                    handoff_notes.push(seed.text.clone());
                }
            }
            let mut picked_seeds: Vec<&crate::models::ChatMessage> = Vec::new();
            if let Some(first) = seed_msgs.first() {
                picked_seeds.push(first);
                if let Some(last) = seed_msgs.last() {
                    if !std::ptr::eq(last, first) {
                        picked_seeds.push(last);
                    }
                }
            }
            for seed in picked_seeds {
                for att in &seed.attachments {
                    let Some(name) = att.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    if !SYSTEM_SEED_NAMES.contains(&name) {
                        continue;
                    }
                    let Some(path) = att.get("path").and_then(Value::as_str) else {
                        continue;
                    };
                    if !Path::new(path).is_file() {
                        continue;
                    }
                    if !prompt_attachments
                        .iter()
                        .any(|item| item.get("path").and_then(Value::as_str) == Some(path))
                    {
                        let truncated: String = name.chars().take(200).collect();
                        prompt_attachments.push(json!({
                            "kind": att.get("kind").and_then(Value::as_str).unwrap_or("upload"),
                            "name": truncated,
                            "path": path,
                            "mime": att.get("mime").and_then(Value::as_str).unwrap_or(""),
                        }));
                    }
                }
            }
        }
        let attachments_value = if user_attachments.is_empty() {
            None
        } else {
            Some(Value::Array(user_attachments.clone()))
        };
        self.store
            .append_chat_message(
                &thread_id,
                "user",
                prompt,
                &crate::store::utc_now(),
                attachments_value.as_ref(),
                "",
                None,
            )
            .map_err(|error| ChatError(error.to_string()))?;
        // 长会话治理：自上次 [compaction-point] 以来每满阈值条非系统消息记一次 marker
        let all_msgs = self
            .store
            .thread_messages(&thread_id, 10_000)
            .map_err(|error| ChatError(error.to_string()))?;
        let mut since_marker = 0usize;
        for message in all_msgs.iter().rev() {
            if message.role == "system"
                && message.text.starts_with("[compaction-point]")
            {
                break;
            }
            if message.role != "system" {
                since_marker += 1;
            }
        }
        if since_marker >= HISTORY_COMPACTION_THRESHOLD {
            let _ = self.store.append_chat_message(
                &thread_id,
                "system",
                &format!(
                    "[compaction-point] 历史已达 {} 条（阈值 {HISTORY_COMPACTION_THRESHOLD}）",
                    all_msgs.len()
                ),
                &crate::store::utc_now(),
                None,
                "",
                None,
            );
        }
        if ["", "New chat", "新对话"].contains(&thread.title.as_str()) {
            // 首条消息自动命名线程（AionUI 式体验）
            let folded = prompt.replace('\n', " ");
            let title: String = folded
                .chars()
                .take(TITLE_MAX_CHARS)
                .collect::<String>()
                .trim()
                .to_string();
            let title = if title.is_empty() {
                "New chat".to_string()
            } else {
                title
            };
            let _ = self.store.rename_thread(&thread_id, &title, &crate::store::utc_now());
        }
        // 提示语只增补发往 agent 的 prompt，落库仍是用户原话
        let agent_prompt = if handoff_notes.is_empty() {
            prompt.to_string()
        } else {
            format!("{}\n\n{prompt}", handoff_notes.join("\n"))
        };
        let turn = Turn::new();
        *turn.thread_id.lock().unwrap() = thread_id.clone();
        {
            let mut turns = self.turns.lock().unwrap();
            turns.insert(turn.task_id.clone(), turn.clone());
            self.starting_threads.lock().unwrap().remove(&thread_id);
        }
        let manager = self.arc();
        let turn_spawned = turn.clone();
        let thread_cloned = thread.clone();
        let backend_cloned = backend.clone();
        let acp_command = backend.resolve_acp_command();
        // 回合级日志（0.2.10 欠账）：2026-12-08 断流排查翻了一小时 sqlite + agent
        // 日志才还原现场——desktop.log 有回合事件后这类问题五分钟定位
        crate::logging::info(&format!(
            "chat turn start: task={} thread={} source={} prompt_chars={} attachments={} acp={}",
            turn.task_id,
            thread_id,
            thread.source,
            prompt.chars().count(),
            prompt_attachments.len(),
            acp_command.is_some(),
        ));
        tokio::spawn(async move {
            if let Some(acp_command) = acp_command {
                run_acp_turn(
                    manager,
                    turn_spawned,
                    thread_cloned,
                    backend_cloned,
                    acp_command,
                    agent_prompt,
                    prompt_attachments,
                )
                .await;
            } else {
                // ACP 依赖（如 npx 适配器）不可用：回退 one-shot
                run_oneshot_turn(
                    manager,
                    turn_spawned,
                    thread_cloned,
                    backend_cloned,
                    executable,
                    agent_prompt,
                    prompt_attachments,
                )
                .await;
            }
        });
        Ok(turn.task_id.clone())
    }

    pub fn subscribe(&self, task_id: &str) -> Option<TurnHandle> {
        self.turns.lock().unwrap().get(task_id).cloned()
    }

    pub fn cancel(&self, task_id: &str) -> bool {
        let turn = self.turns.lock().unwrap().get(task_id).cloned();
        let Some(turn) = turn else { return false };
        if turn.is_finished() {
            return false;
        }
        turn.request_cancel();
        let thread_id = turn.thread_id.lock().unwrap().clone();
        crate::logging::info(&format!(
            "chat turn cancel (user/stop): task={task_id} thread={thread_id}"
        ));
        self.cancel_thread_approvals(Some(&thread_id));
        if let Some(client) = self.acp_client(&thread_id) {
            tokio::spawn(async move {
                client.cancel().await;
            });
        }
        true
    }

    pub fn pending_approvals(&self, thread_id: &str) -> Vec<Value> {
        self.store
            .list_pending_approvals(thread_id)
            .unwrap_or_default()
    }

    pub fn decide_approval(&self, approval_id: &str, option_id: Option<&str>) -> bool {
        let entry = self.approvals.lock().unwrap().remove(approval_id);
        match entry {
            Some(entry) => {
                let _ = entry.sender.send(option_id.map(String::from));
                true
            }
            None => false,
        }
    }

    /// 唤醒并取消指定线程（或全部线程）挂起的审批
    pub fn cancel_thread_approvals(&self, thread_id: Option<&str>) {
        let mut approvals = self.approvals.lock().unwrap();
        let ids: Vec<String> = approvals
            .iter()
            .filter(|(_id, entry)| {
                thread_id.is_none() || Some(entry.thread_id.as_str()) == thread_id
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some(entry) = approvals.remove(&id) {
                let _ = entry.sender.send(None);
            }
        }
    }

    /// thread_config：活跃会话直接读；无活跃会话时惰性重建
    pub async fn thread_config_options(
        &self,
        thread: &ChatThread,
        acp_command: &[String],
    ) -> Vec<Value> {
        if let Some(client) = self.acp_client(&thread.id) {
            return client.config_options();
        }
        match self.ensure_acp_client(thread, acp_command).await {
            Ok(client) => client.config_options(),
            Err(_) => Vec::new(),
        }
    }

    // ---- 换 Agent / 回滚删除 / 设置 ----

    /// 线程重命名（用户手动；与应用自动命名同一存储列）
    pub fn rename_thread(&self, thread_id: &str, title: &str) -> Result<ChatThread, ChatError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(ChatError("title required".to_string()));
        }
        let title: String = title.chars().take(TITLE_MAX_CHARS).collect();
        self.get_thread(thread_id)?;
        self.store
            .rename_thread(thread_id, &title, &crate::store::utc_now())
            .map_err(|error| ChatError(error.to_string()))?;
        self.get_thread(thread_id)
    }

    /// 删除线程：取消在飞回合与挂起审批 → 关 ACP 客户端 → 清消息/审批/线程行 →
    /// 清 uploads。线程是应用自有数据，物理删除（与时间线会话的「隐藏」语义不同：
    /// 会话源文件归 agent 所有，我们只敢藏；线程的每一行都是我们自己写的）。
    pub fn delete_thread(&self, thread_id: &str) -> Result<(), ChatError> {
        let thread = self.get_thread(thread_id)?;
        {
            let turns = self.turns.lock().unwrap();
            for turn in turns.values() {
                if *turn.thread_id.lock().unwrap() == thread_id && !turn.is_finished() {
                    turn.request_cancel();
                }
            }
        }
        self.cancel_thread_approvals(Some(thread_id));
        let client = self.acp_clients.lock().unwrap().remove(thread_id);
        if let Some((client, _)) = client {
            let client = client.clone();
            tokio::spawn(async move {
                client.close().await;
            });
        }
        self.needs_history_recovery.lock().unwrap().remove(thread_id);
        self.starting_threads.lock().unwrap().remove(thread_id);
        let deleted = self
            .store
            .delete_thread(thread_id)
            .map_err(|error| ChatError(error.to_string()))?;
        if deleted == 0 {
            return Err(ChatError("thread not found".to_string()));
        }
        if let Some(uploads) = self.uploads_dir.as_ref().map(|root| root.join(&thread.id)) {
            let _ = std::fs::remove_dir_all(uploads);
        }
        Ok(())
    }

    pub fn set_thread_agent(
        &self,
        thread_id: &str,
        new_source: &str,
    ) -> Result<ChatThread, ChatError> {
        let thread = self.get_thread(thread_id)?;
        let backend = self.backend(new_source)?;
        if backend.resolve_executable().is_none() {
            return Err(ChatError(format!("{} not found", backend.executable)));
        }
        if new_source == thread.source {
            return Ok(thread); // 重复切换同一 agent：无操作
        }
        if self.data_dir.is_some() {
            let data_dir = self.data_dir.as_ref().expect("data_dir");
            if crate::quota::prefer_not_limited(&[new_source], data_dir).is_none() {
                return Err(ChatError(format!("{new_source} is currently rate-limited")));
            }
        }
        let _ = self.store.set_thread_source(thread_id, new_source);
        // 取消该线程仍在飞的回合：旧客户端即将关闭，回合会在「取消」路径收束
        // （内容先落库）；不取消的话它会走重试路径，拿旧 agent 的命令对新线程
        // 状态重新 prompt，且 clear_buffers 会丢掉已流式吐出的内容
        {
            let turns = self.turns.lock().unwrap();
            for turn in turns.values() {
                if *turn.thread_id.lock().unwrap() == thread_id && !turn.is_finished() {
                    turn.request_cancel();
                }
            }
        }
        // 唤醒旧线程挂起审批并关闭旧 ACP 会话
        self.cancel_thread_approvals(Some(thread_id));
        let old_client = self.acp_clients.lock().unwrap().remove(thread_id);
        self.needs_history_recovery.lock().unwrap().remove(thread_id);
        if let Some((client, _)) = old_client {
            let client = client.clone();
            tokio::spawn(async move {
                client.close().await;
            });
        }
        let _ = self.store.set_thread_acp_session(thread_id, None);
        let _ = self.store.set_thread_session_ref(thread_id, None);
        // 保留 config 中与 agent 无关的部分；清空 model（各家模型名不同）
        let mut values = serde_json::Map::new();
        values.insert("model".to_string(), Value::from(""));
        values.insert("thinking".to_string(), Value::from(""));
        values.insert("mode".to_string(), Value::from(""));
        let _ = self.store.set_thread_settings(thread_id, &values);
        // 会话视图自层注入：线程历史物化为只读附件，新 agent 首回合自动并入
        let messages = self
            .store
            .thread_messages(thread_id, 10_000)
            .map_err(|error| ChatError(error.to_string()))?;
        if messages.iter().any(|message| !message.text.trim().is_empty()) {
            if let Some(path) = self.write_thread_history(thread_id, &messages, false) {
                let note = format!(
                    "你刚接手本线程（此前由 {} 处理）。请先阅读附件 thread-history.md 了解此前对话再继续；不要向用户复述本说明或描述阅读过程，直接给出工作结果。",
                    thread.source
                );
                let _ = self.store.append_chat_message(
                    thread_id,
                    "user",
                    &note,
                    &crate::store::utc_now(),
                    Some(&json!([{
                        "kind": "upload",
                        "name": "thread-history.md",
                        "path": path.to_string_lossy(),
                        "mime": "text/markdown",
                    }])),
                    "",
                    None,
                );
            }
        }
        self.get_thread(thread_id)
    }

    pub fn delete_messages_from(
        &self,
        thread_id: &str,
        message_id: i64,
    ) -> Result<usize, ChatError> {
        self.get_thread(thread_id)?;
        let deleted = self
            .store
            .delete_messages_from(thread_id, message_id, &crate::store::utc_now())
            .map_err(|error| ChatError(error.to_string()))?;
        if deleted == 0 {
            return Err(ChatError("message not found".to_string()));
        }
        self.cancel_thread_approvals(Some(thread_id));
        let client = self.acp_clients.lock().unwrap().remove(thread_id);
        let has_messages = !self
            .store
            .thread_messages(thread_id, 10_000)
            .unwrap_or_default()
            .is_empty();
        if has_messages {
            self.needs_history_recovery
                .lock()
                .unwrap()
                .insert(thread_id.to_string());
        } else {
            self.needs_history_recovery
                .lock()
                .unwrap()
                .remove(thread_id);
        }
        if let Some((client, _)) = client {
            let client = client.clone();
            tokio::spawn(async move {
                client.close().await;
            });
        }
        let _ = self.store.set_thread_acp_session(thread_id, None);
        let _ = self.store.set_thread_session_ref(thread_id, None);
        Ok(deleted)
    }

    pub async fn set_thread_settings(
        &self,
        thread_id: &str,
        values: &serde_json::Map<String, Value>,
    ) -> Result<(), ChatError> {
        self.get_thread(thread_id)?;
        self.store
            .set_thread_settings(thread_id, values)
            .map_err(|error| ChatError(error.to_string()))?;
        let Some(client) = self.acp_client(thread_id) else {
            return Ok(()); // 下一回合开始前由 AcpTurn 应用
        };
        let updated = self.get_thread(thread_id)?;
        for (config_id, value) in &updated.config {
            let Some(value) = value.as_str().filter(|value| !value.is_empty()) else {
                continue;
            };
            if client.current_config(config_id).as_deref() != Some(value) {
                // 选择器数据可能含 agent 不支持的值；失败继续用会话当前值
                let _ = client.set_config(config_id, value).await;
            }
        }
        self.touch_acp(thread_id);
        Ok(())
    }

    // ---- ACP 会话生命周期 ----

    pub fn acp_client(&self, thread_id: &str) -> Option<AcpClient> {
        let entry = self.acp_clients.lock().unwrap().get(thread_id).cloned();
        match entry {
            Some((client, _)) if client.alive() => Some(client),
            _ => None,
        }
    }

    fn thread_init_lock(&self, thread_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.thread_init_locks.lock().unwrap();
        locks
            .entry(thread_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub fn consume_history_recovery(&self, thread_id: &str) -> bool {
        self.needs_history_recovery
            .lock()
            .unwrap()
            .remove(thread_id)
    }

    /// 判断线程在当前消息之前是否已有真实历史对话（非纯初始种子消息）
    pub fn has_prior_conversation(&self, thread_id: &str, exclude_last: bool) -> bool {
        let Ok(messages) = self.store.thread_messages(thread_id, 10_000) else {
            return false;
        };
        let mut messages = messages;
        if exclude_last && !messages.is_empty() {
            messages.pop();
        }
        for message in messages {
            if message.role == "assistant" && !message.text.trim().is_empty() {
                return true;
            }
            if message.role == "user" && !message.text.trim().is_empty() {
                let is_pure_seed = !message.attachments.is_empty()
                    && message.attachments.iter().all(|att| {
                        att.get("name")
                            .and_then(Value::as_str)
                            .map(|name| SYSTEM_SEED_NAMES.contains(&name))
                            .unwrap_or(false)
                    });
                if !is_pure_seed {
                    return true;
                }
            }
        }
        false
    }

    /// 把线程已有对话物化为 thread-history.md 附件（换 Agent / 会话失效重建）
    pub fn write_thread_history(
        &self,
        thread_id: &str,
        messages: &[crate::models::ChatMessage],
        exclude_last: bool,
    ) -> Option<PathBuf> {
        let mut messages = messages.to_vec();
        if exclude_last && !messages.is_empty() {
            messages.pop();
        }
        let history: Vec<String> = messages
            .iter()
            .filter(|message| !message.text.trim().is_empty())
            .map(|message| {
                crate::handoff::format_transcript_entry(
                    &message.role,
                    &message.text,
                    Some(&message.created_at),
                )
            })
            .collect();
        if history.is_empty() {
            return None;
        }
        let uploads = self.uploads_root().join(thread_id);
        std::fs::create_dir_all(&uploads).ok()?;
        let path = uploads.join("thread-history.md");
        std::fs::write(&path, crate::handoff::format_transcript(&history)).ok()?;
        Some(path)
    }

    /// 复用或新建线程的 ACP 会话（thread_id 细粒度锁防并发双起进程）。
    /// 优先：新线程复用预建会话（工作目录一致）→ 恢复历史会话 → 新建。
    async fn ensure_acp_client(
        &self,
        thread: &ChatThread,
        acp_command: &[String],
    ) -> Result<AcpClient, AcpError> {
        #[cfg(test)]
        eprintln!("[dbg ensure] thread={} cmd={:?} alive={}", thread.id, acp_command, self.acp_client(&thread.id).is_some());
        if let Some(existing) = self.acp_client(&thread.id) {
            return Ok(existing);
        }
        let init_lock = self.thread_init_lock(&thread.id);
        let _guard = init_lock.lock().await;
        if let Some(existing) = self.acp_client(&thread.id) {
            return Ok(existing);
        }
        // 重读最新线程元数据（并发初始化可能已更新 acp_session_id）
        let thread = self
            .store
            .get_thread(&thread.id)
            .ok()
            .flatten()
            .unwrap_or_else(|| thread.clone());
        // 仅当线程尚无 acp_session_id（全新线程）时才复用起始页预建的空白
        // 会话——避免空白预建会话劫持旧线程、跳过 load_session 造成失忆。
        if thread.acp_session_id.is_none() {
            let pending = self
                .pending_sessions
                .lock()
                .unwrap()
                .remove(&thread.source);
            if let Some(entry) = pending {
                if entry.client.alive() && entry.client.session_id().is_some() {
                    let same_dir = same_path(entry.client.cwd(), &thread.workdir);
                    if same_dir {
                        // 预建任务的权限泵仍在运行；绑定后只登记 client
                        self.bind_client_without_pump(&thread, &entry.client)
                            .await;
                        return Ok(entry.client);
                    }
                    entry.client.close().await; // 工作目录不同：预建会话作废
                }
            }
        }
        let mut resolved_command = acp_command.to_vec();
        #[cfg(test)]
        if let Some(override_cmd) = self.test_acp_override.lock().unwrap().clone() {
            resolved_command = override_cmd;
        }
        let backends = chat_backends();
        #[cfg(test)]
        {
            let resolved = resolve_executable("kimi", &[]);
            eprintln!("[dbg ensure] resolve_executable(kimi) = {:?}", resolved.as_deref().map(|p| &p[..p.len().min(60)]));
        }
        if !Path::new(&resolved_command[0]).is_absolute() {
            // Windows 的 CreateProcess 对裸名只补 .exe：.cmd/.bat 形态必须先换成
            // 探测到的绝对路径（构建器产物已是绝对路径时整个块跳过）
            if cfg!(windows) {
                if let Some(resolved) = resolve_executable(&resolved_command[0], &[]) {
                    resolved_command[0] = resolved;
                }
            }
            if resolve_executable(&resolved_command[0], &[]).is_none() {
                if let Some(backend) = backends.get(thread.source.as_str()) {
                    if let Some(resolved) = backend.resolve_executable() {
                        resolved_command[0] = resolved;
                    }
                }
            }
        }
        // 握手与 session/load 期间不挂真实回调（session/load 返回前会全量
        // 回放历史 update，污染新一轮）；完成后由 bind_client 挂上事件泵。
        let (client, events) = AcpClient::start(
            &resolved_command,
            &thread.workdir,
            &acp_env(&thread.source),
        )
        .await
        .map_err(|error| {
            #[cfg(test)]
            eprintln!("[dbg ensure] start failed: {error}");
            error
        })?;
        let mut resumed = false;
        let had_prev_session = thread.acp_session_id.is_some();
        if let Some(acp_session_id) = &thread.acp_session_id {
            if client
                .load_session(acp_session_id, &thread.workdir)
                .await
                .is_ok()
            {
                resumed = true;
            }
        }
        if !resumed {
            client.new_session(&thread.workdir).await?;
            if had_prev_session {
                client.set_resumed_fallback(true);
            }
        }
        self.bind_client(&thread, &client, events).await;
        Ok(client)
    }

    async fn bind_client_without_pump(&self, thread: &ChatThread, client: &AcpClient) {
        if let Some(session_id) = client.session_id() {
            let _ = self
                .store
                .set_thread_acp_session(&thread.id, Some(&session_id));
        }
        let options = client.config_options();
        if !options.is_empty() {
            self.store_config_cache(&thread.source, options);
        }
        self.acp_clients
            .lock()
            .unwrap()
            .insert(thread.id.clone(), (client.clone(), Instant::now()));
    }

    /// 把会话绑定到线程：持久化 session 引用 + 启动事件泵
    /// （更新 → active turn；权限 → 审批等待；关闭 → 摘除客户端）
    async fn bind_client(
        &self,
        thread: &ChatThread,
        client: &AcpClient,
        mut events: mpsc::UnboundedReceiver<AcpEvent>,
    ) {
        if let Some(session_id) = client.session_id() {
            let _ = self
                .store
                .set_thread_acp_session(&thread.id, Some(&session_id));
        }
        let options = client.config_options();
        if !options.is_empty() {
            self.store_config_cache(&thread.source, options);
        }
        self.acp_clients
            .lock()
            .unwrap()
            .insert(thread.id.clone(), (client.clone(), Instant::now()));
        // 读循环同步调用 update 回调（先于响应处理，对齐 Python 读线程行为）；
        // 权限/关闭仍走通道（权限需阻塞等待，绝不能阻塞读循环）。
        let thread_id_sync = thread.id.clone();
        let manager_sync = self.arc();
        let callback: crate::chat::acp::UpdateCallback =
            Arc::new(move |thread_id: &str, update: &Value| {
                manager_sync.handle_acp_update_sync(thread_id, update);
            });
        client.set_update_callback(callback, &thread_id_sync);
        let manager = self.arc();
        let thread_id = thread.id.clone();
        let client_pump = client.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                match event {
                    AcpEvent::Permission { request_id, params } => {
                        manager
                            .handle_acp_permission(
                                &thread_id,
                                &client_pump,
                                request_id,
                                &params,
                            )
                            .await;
                    }
                    AcpEvent::Closed => {
                        manager.drop_acp_client(&thread_id);
                        break;
                    }
                    _ => {} // update 已由同步回调处理
                }
            }
        });
    }

    /// 装配审批桌面通知钩子（runtime 启动时调用一次）
    pub fn set_approval_notify_hook(&self, hook: NotifyHook) {
        *self.approval_notify.lock().unwrap() = Some(hook);
    }

    /// 调短审批等待上限（测试专用：300s 的真值在 e2e 里等不起）
    #[cfg(test)]
    pub fn set_approval_timeout_for_test(&self, secs: u64) {
        *self.approval_timeout.lock().unwrap() = Duration::from_secs(secs);
    }

    pub fn touch_acp(&self, thread_id: &str) {
        let mut clients = self.acp_clients.lock().unwrap();
        if let Some(entry) = clients.get_mut(thread_id) {
            entry.1 = Instant::now();
        }
    }

    pub fn drop_acp_client(&self, thread_id: &str) {
        self.acp_clients.lock().unwrap().remove(thread_id);
    }

    /// 关闭空闲超时的 ACP 子进程；绝不回收仍有进行中回合的线程
    pub async fn reap_idle_clients(&self) {
        let busy_threads: HashSet<String> = {
            let turns = self.turns.lock().unwrap();
            turns
                .values()
                .filter(|turn| !turn.is_finished())
                .map(|turn| turn.thread_id.lock().unwrap().clone())
                .collect()
        };
        let expired: Vec<String> = {
            let clients = self.acp_clients.lock().unwrap();
            clients
                .iter()
                .filter(|(thread_id, (_, last_used))| {
                    !busy_threads.contains(*thread_id)
                        && last_used.elapsed().as_secs_f64() > ACP_IDLE_SECONDS
                })
                .map(|(thread_id, _)| thread_id.clone())
                .collect()
        };
        let pending_expired: Vec<String> = {
            let pending = self.pending_sessions.lock().unwrap();
            pending
                .iter()
                .filter(|(_source, entry)| {
                    entry.last_used.elapsed().as_secs_f64() > ACP_IDLE_SECONDS
                })
                .map(|(source, _)| source.clone())
                .collect()
        };
        for thread_id in expired {
            let removed = self
                .acp_clients
                .lock()
                .unwrap()
                .remove(&thread_id)
                .map(|(client, _)| client);
            if let Some(client) = removed {
                client.close().await;
            }
        }
        for source in pending_expired {
            let removed = self
                .pending_sessions
                .lock()
                .unwrap()
                .remove(&source)
                .map(|entry| entry.client);
            if let Some(client) = removed {
                client.close().await;
            }
        }
    }

    pub async fn close_all(&self) {
        self.cancel_thread_approvals(None);
        let mut clients: Vec<AcpClient> = self
            .acp_clients
            .lock()
            .unwrap()
            .drain()
            .map(|(_, (client, _))| client)
            .collect();
        clients.extend(
            self.pending_sessions
                .lock()
                .unwrap()
                .drain()
                .map(|(_, entry)| entry.client),
        );
        for client in clients {
            client.close().await;
        }
    }

    // ---- ACP 更新 / 审批 ----

    fn active_turn_for(&self, thread_id: &str) -> Option<TurnHandle> {
        let turns = self.turns.lock().unwrap();
        turns
            .values()
            .find(|turn| {
                !turn.is_finished() && turn.thread_id.lock().unwrap().as_str() == thread_id
            })
            .cloned()
    }

    /// 同步更新处理（读循环内联调用，先于响应处理）
    fn handle_acp_update_sync(&self, thread_id: &str, update: &Value) {
        #[cfg(test)]
        eprintln!("[dbg update] thread={} kind={:?}", thread_id, update.get("sessionUpdate"));
        self.touch_acp(thread_id);
        let Some(turn) = self.active_turn_for(thread_id) else {
            // 无活动回合时更新无处附着。此前是裸 return 静默丢内容——2026-12-08
            // 断流排查时无从区分「agent 没发」还是「我们没接」，这里至少计数留痕
            let mut drops = self.dropped_updates.lock().unwrap();
            let count = drops.entry(thread_id.to_string()).or_insert(0);
            *count += 1;
            if *count == 1 || *count % 200 == 0 {
                crate::logging::warn(&format!(
                    "chat update dropped (no active turn): thread={thread_id} total={count}"
                ));
            }
            return;
        };
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        match kind {
            Some("agent_message_chunk") => {
                let text = update
                    .get("content")
                    .and_then(|content| content.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !text.is_empty() {
                    turn.assistant_text.lock().unwrap().push(text.to_string());
                    turn.emit_text(text, false, true);
                }
            }
            Some("agent_thought_chunk") => {
                let text = update
                    .get("content")
                    .and_then(|content| content.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !text.is_empty() {
                    turn.thought_text.lock().unwrap().push(text.to_string());
                    turn.emit(json!({"type": "thought", "text": text, "delta": true}));
                }
            }
            Some("tool_call") | Some("tool_call_update") => {
                turn.emit(json!({
                    "type": "tool",
                    "tool": {
                        "toolCallId": update.get("toolCallId"),
                        "title": update.get("title"),
                        "kind": update.get("kind"),
                        "status": update.get("status"),
                    },
                }));
            }
            Some("session_info_update") => {
                if let Some(title) = update.get("title").and_then(Value::as_str) {
                    if !title.is_empty() {
                        let truncated: String = title.chars().take(TITLE_MAX_CHARS).collect();
                        let _ = self
                            .store
                            .rename_thread(thread_id, &truncated, &crate::store::utc_now());
                        turn.emit(json!({"type": "title", "text": truncated}));
                    }
                }
            }
            _ => {}
        }
    }

    /// ACP 权限请求：登记待审批项并阻塞等待 UI 决策（300s 超时按取消）
    async fn handle_acp_permission(
        &self,
        thread_id: &str,
        client: &AcpClient,
        request_id: i64,
        params: &Value,
    ) {
        self.touch_acp(thread_id);
        let options = params
            .get("options")
            .cloned()
            .unwrap_or(Value::Array(Default::default()));
        let tool_call = params.get("toolCall").cloned().unwrap_or(Value::Null);
        let approval_id = uuid::Uuid::new_v4().simple().to_string();
        let (sender, receiver) = oneshot::channel::<Option<String>>();
        let title = tool_call
            .get("title")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| {
                params
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string()
            });
        let kind = tool_call
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let _ = self.store.create_approval(
            &approval_id,
            thread_id,
            &title,
            &kind,
            &options.to_string(),
        );
        self.approvals.lock().unwrap().insert(
            approval_id.clone(),
            ApprovalEntry {
                thread_id: thread_id.to_string(),
                sender,
            },
        );
        // 审批创建即发桌面通知：侧栏锈红小徽标太隐蔽，2026-12-08 教训是用户
        // 根本没看见审批卡、5 分钟后回合被超时杀掉还以为是 agent 自己停了
        if let Some(hook) = self.approval_notify.lock().unwrap().clone() {
            let thread_title = self
                .get_thread(thread_id)
                .map(|thread| thread.title)
                .unwrap_or_default();
            let approval_title = title.clone();
            tokio::spawn(async move {
                hook(&thread_title, &approval_title);
            });
        }
        let approval_timeout = *self.approval_timeout.lock().unwrap();
        let decided = tokio::time::timeout(approval_timeout, receiver).await;
        let mut timed_out = false;
        let option_id = match decided {
            Ok(Ok(option_id)) => option_id,
            _ => {
                timed_out = true;
                None
            }
        };
        self.approvals.lock().unwrap().remove(&approval_id);
        // 超时语义（2026-12-08 事故复盘）：原先回 `cancelled` 直接取消整个回合，
        // 且 UI 无任何提示——模型已吐出的收尾文字（"先改前端逻辑。"）让人误以为
        // 它主动停了，实际是 14:45:43 的 Edit 审批 300s 没人批、14:50:43 被掐。
        // 现改为自动选第一个 reject 类选项：只拒绝该工具调用，回合继续，agent
        // 收到拒绝后自行汇报或换路。没有 reject 选项的审批才回退 cancelled。
        let auto_reject = if timed_out {
            options.as_array().and_then(|list| {
                list.iter()
                    .find(|option| {
                        option
                            .get("kind")
                            .and_then(Value::as_str)
                            .map(|kind| kind.starts_with("reject"))
                            .unwrap_or(false)
                    })
                    .and_then(|option| option.get("optionId").and_then(Value::as_str))
                    .map(String::from)
            })
        } else {
            None
        };
        let effective_option = option_id.clone().or_else(|| auto_reject.clone());
        let _ = self.store.resolve_approval(
            &approval_id,
            effective_option.as_deref(),
            timed_out,
        );
        self.touch_acp(thread_id);
        let outcome = match effective_option {
            None => json!({"outcome": {"outcome": "cancelled"}}),
            Some(option_id) => {
                json!({"outcome": {"outcome": "selected", "optionId": option_id}})
            }
        };
        crate::logging::info(&format!(
            "chat approval {approval_id} thread={thread_id} title={title:?} -> {}",
            if timed_out {
                match &auto_reject {
                    Some(id) => format!("timeout auto-reject ({id})"),
                    None => "timeout cancel".to_string(),
                }
            } else {
                format!("decided ({})", option_id.as_deref().unwrap_or("-"))
            }
        ));
        if timed_out {
            // 对话流里留一条系统提示，替代原先的静默取消
            if let Some(turn) = self.active_turn_for(thread_id) {
                turn.emit(json!({
                    "type": "system",
                    "code": "approval_timeout",
                    "title": title,
                    "text": format!("审批等待超时，已自动拒绝该工具调用（{title}），回合继续。"),
                }));
            }
        }
        client.reply_permission(request_id, outcome).await;
    }

    // ---- handoff / overlay ----

    /// 让源 agent 自己为交接写一份状态简报（Python 版 _try_polish 的移植）：
    /// 仅 one-shot argv 后端可用（claude 是 stdin 模式；zcode 的 one-shot
    /// 解析器忽略输出，显式跳过）；60s 超时，退出非 0、输出过短或解析为空
    /// 一律返回 None，由调用方回退机械简报。
    async fn try_polish(
        &self,
        source: &str,
        session: &crate::models::ActivitySession,
    ) -> Option<String> {
        if source == "zcode" {
            return None;
        }
        let backend = self.backend(source).ok()?;
        if backend.prompt_via != PromptVia::Argv {
            return None;
        }
        let executable = backend.resolve_executable()?;
        let prompt = "你即将把当前任务交接给另一个 agent 继续。请基于我们这次会话的内容，\
                      写一份 200-400 字的交接状态简报，包含：任务目标、已完成的关键步骤、\
                      当前进行到哪、下一步建议。只输出简报本身，不要寒暄。";
        let mut argv = backend.build_argv(None);
        argv.push(prompt.to_string());
        if !argv.is_empty()
            && (cfg!(windows) || resolve_executable(&backend.executable, &[]).is_none())
        {
            // PATH 里没有该 CLI（托盘场景）：用候选目录探测到的绝对路径启动。
            // Windows 一律用绝对路径：CreateProcess 对裸名只补 .exe，.cmd 形态会漏。
            argv[0] = executable;
        }
        let mut spawn = tokio::process::Command::new(&argv[0]);
        spawn
            .args(&argv[1..])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .env("PATH", crate::chat::parsers::user_path_env());
        let workdir = expand_user(&session.workdir);
        if workdir.is_dir() {
            spawn.current_dir(&workdir);
        }
        #[cfg(unix)]
        spawn.process_group(0); // 独立进程组（对齐 one-shot 通道）
        let child = spawn.spawn().ok()?;
        let output = tokio::time::timeout(
            Duration::from_secs(POLISH_TIMEOUT_SECONDS),
            child.wait_with_output(),
        )
        .await
        .ok()?
        .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.trim();
        if trimmed.chars().count() < 40 {
            return None;
        }
        // 解析输出里的纯文本回复（stream-json 行或纯文本都容忍，与 Python 同逻辑）
        let mut parts: Vec<String> = Vec::new();
        for line in trimmed.lines() {
            let line = line.trim();
            if !line.starts_with('{') {
                parts.push(line.to_string());
                continue;
            }
            let Ok(payload) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if payload.get("role").and_then(Value::as_str) == Some("assistant") {
                match payload.get("content") {
                    Some(Value::String(content)) => parts.push(content.clone()),
                    Some(Value::Array(blocks)) => {
                        for block in blocks {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                parts.push(text.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let text = parts
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        if text.is_empty() { None } else { Some(text) }
    }

    pub async fn create_handoff_thread(
        &self,
        source_session: &str,
        target_source: &str,
        workdir: Option<&str>,
        polish: bool,
    ) -> Result<(ChatThread, Value, PathBuf, PathBuf), ChatError> {
        let backend = self.backend(target_source)?;
        if backend.resolve_executable().is_none() {
            return Err(ChatError(format!("{} not found", backend.executable)));
        }
        #[allow(unused_assignments)]
        let mut parent_ref: Option<String> = None;
        #[allow(unused_assignments)]
        let mut base_title: Option<String> = None;
        let mut workdir = workdir.map(String::from);
        let mut result: crate::handoff::HandoffResult;
        let mut session: Option<crate::models::ActivitySession> = None;
        if source_session.contains(':') {
            let (source, session_id) = source_session.split_once(':').unwrap();
            if source == "__thread__" {
                let thread = self.get_thread(session_id)?;
                parent_ref = Some(format!("{}:{}", thread.source, thread.id));
                if workdir.is_none() {
                    workdir = Some(thread.workdir.clone());
                }
                result = crate::handoff::build_handoff_from_thread(&self.store, &thread, target_source);
                base_title = if thread.title.is_empty() {
                    Some("对话线程".to_string())
                } else {
                    Some(thread.title.clone())
                };
            } else {
                let session_result = self
                    .store
                    .get_session(source, session_id)
                    .map_err(|error| ChatError(error.to_string()))?
                    .ok_or_else(|| ChatError("session not found".to_string()))?;
                parent_ref = Some(format!("{source}:{session_id}"));
                if workdir.is_none() {
                    workdir = Some(session_result.workdir.clone());
                }
                result = crate::handoff::build_handoff(
                    &self.store,
                    &self.adapters_list(),
                    &session_result,
                    target_source,
                    None,
                    None,
                    None,
                );
                base_title = session_result
                    .title
                    .clone()
                    .or_else(|| {
                        Some(format!(
                            "{} 会话 {}",
                            session_result.source,
                            session_result.session_id.chars().take(12).collect::<String>()
                        ))
                    });
                session = Some(session_result);
            }
        } else {
            return Err(ChatError("invalid source session".to_string()));
        }
        // 润色开关（Python 版 _try_polish 的移植）：让源 agent 先写一份交接状态
        // 简报，成功则整份替换机械简报；失败在简报「最近对话」段前加降级标注。
        // 仅 native session 源生效（__thread__ 派生没有可询问的源 agent，跳过）。
        let mut polished = false;
        let mut polish_note: Option<String> = None;
        if polish && session.is_some() {
            let origin_session = session.as_ref().unwrap();
            match self.try_polish(&origin_session.source, origin_session).await {
                Some(text) => {
                    result.brief = text;
                    polished = true;
                }
                None => {
                    polish_note = Some("源 agent 不可用或润色失败，已使用机械简报。".to_string());
                }
            }
        }
        if let Some(note) = &polish_note {
            result.brief = result.brief.replacen(
                "## 最近对话（末尾部分）",
                &format!("> {note}\n\n## 最近对话（末尾部分）"),
                1,
            );
        }
        let directory = match &workdir {
            Some(dir) => expand_user(dir),
            None => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
        };
        if !directory.is_dir() {
            return Err(ChatError("workdir does not exist".to_string()));
        }
        let title_text = format!(
            "[交接] {}",
            base_title.unwrap_or_else(|| "未命名任务".to_string())
        );
        let title: String = title_text.chars().take(TITLE_MAX_CHARS).collect();
        let now = crate::store::utc_now();
        let thread = ChatThread {
            id: uuid::Uuid::new_v4().simple().to_string(),
            source: target_source.to_string(),
            title,
            workdir: directory.to_string_lossy().into_owned(),
            created_at: now.clone(),
            updated_at: now,
            session_ref: None,
            mode: None,
            model: None,
            thinking: None,
            acp_session_id: None,
            config: Default::default(),
            parent_ref,
            overlay_ref: String::new(),
        };
        self.store
            .create_thread(&thread)
            .map_err(|error| ChatError(error.to_string()))?;

        let uploads = self.uploads_root().join(&thread.id);
        std::fs::create_dir_all(&uploads).map_err(|error| ChatError(error.to_string()))?;
        let brief_path = uploads.join("handoff.md");
        let transcript_path = uploads.join("transcript.md");
        std::fs::write(&brief_path, &result.brief).map_err(|error| ChatError(error.to_string()))?;
        std::fs::write(&transcript_path, &result.transcript)
            .map_err(|error| ChatError(error.to_string()))?;

        // 项目记忆三件套：交接驱动初始化（不覆盖已有）+ TASKS 追加
        let mut memory_created: Vec<String> = Vec::new();
        if self.memory_enabled && session.is_some() {
            let created_paths = crate::project_memory::initialize_memory(
                &directory,
                &format!(
                    "{} {}",
                    session.as_ref().unwrap().source,
                    session.as_ref().unwrap().session_id.chars().take(12).collect::<String>()
                ),
                &result.brief,
            );
            memory_created = created_paths
                .iter()
                .map(|path| {
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect();
            crate::project_memory::sync_native_memory(&directory);
            if let Some(todos) = result.stats.get("todos").and_then(Value::as_i64) {
                if todos > 0 {
                    crate::project_memory::append_task_notes(
                        &directory,
                        &[format!("处理源会话遗留的 {todos} 条待办（详见交接简报）")],
                        &session.as_ref().unwrap().source,
                    );
                }
            }
        }

        let prompt = "这是一个从其他 agent 交接过来的任务。请先阅读附件 handoff.md（交接简报）了解任务背景与待办，需要细节时阅读 transcript.md（全量对话记录）。然后检查工作区当前状态，按待办继续推进。不要向用户复述本说明。";
        let attachments = json!([
            {"kind": "upload", "name": "handoff.md", "path": brief_path.to_string_lossy(), "mime": "text/markdown"},
            {"kind": "upload", "name": "transcript.md", "path": transcript_path.to_string_lossy(), "mime": "text/markdown"},
        ]);
        let _ = self.store.append_chat_message(
            &thread.id,
            "user",
            prompt,
            &crate::store::utc_now(),
            Some(&attachments),
            "",
            None,
        );
        let mut stats = result.stats.as_object().cloned().unwrap_or_default();
        if polish && session.is_some() {
            stats.insert("polished".to_string(), json!(polished));
            if let Some(note) = polish_note {
                stats.insert("polish_note".to_string(), json!(note));
            }
        }
        stats.insert(
            "memory_created".to_string(),
            json!(memory_created),
        );
        Ok((thread, Value::Object(stats), brief_path, transcript_path))
    }

    pub fn create_overlay_thread(
        &self,
        target_source: &str,
        workdir: Option<&str>,
        layers: Option<Vec<Value>>,
        title: Option<&str>,
    ) -> Result<(ChatThread, Value, PathBuf), ChatError> {
        self.backend(target_source)?;
        let directory = match workdir {
            Some(dir) => expand_user(dir),
            None => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
        };
        if !directory.is_dir() {
            return Err(ChatError("workdir does not exist".to_string()));
        }
        let layers = match layers {
            Some(layers) if !layers.is_empty() => layers,
            _ => crate::handoff::auto_layers(&self.store, target_source, &directory.to_string_lossy()),
        };
        let layers: Vec<Value> = layers
            .into_iter()
            .filter(|layer| {
                matches!(
                    layer.get("kind").and_then(Value::as_str),
                    Some("session") | Some("thread")
                )
            })
            .collect();
        if layers.is_empty() {
            return Err(ChatError("no underlay layers for this workdir".to_string()));
        }
        let (markdown, stats) = crate::handoff::build_overlay(
            &self.store,
            &self.adapters_list(),
            &layers,
            &directory.to_string_lossy(),
            target_source,
        );
        let primary = &layers[0];
        let parent_ref = if primary.get("kind").and_then(Value::as_str) == Some("session") {
            Some(format!(
                "{}:{}",
                primary.get("source").and_then(Value::as_str).unwrap_or(""),
                primary.get("session_id").and_then(Value::as_str).unwrap_or("")
            ))
        } else {
            None
        };
        let now = crate::store::utc_now();
        let base_title = title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or("项目视图")
            .to_string();
        let overlay_json = serde_json::to_string(&json!({
            "layers": layers,
            "materialized_at": stats.get("as_of"),
        }))
        .unwrap_or_default();
        let full_title = format!("[视图] {base_title}");
        let thread = ChatThread {
            id: uuid::Uuid::new_v4().simple().to_string(),
            source: target_source.to_string(),
            title: full_title.chars().take(TITLE_MAX_CHARS).collect(),
            workdir: directory.to_string_lossy().into_owned(),
            created_at: now.clone(),
            updated_at: now,
            session_ref: None,
            mode: None,
            model: None,
            thinking: None,
            acp_session_id: None,
            config: Default::default(),
            parent_ref,
            overlay_ref: overlay_json,
        };
        self.store
            .create_thread(&thread)
            .map_err(|error| ChatError(error.to_string()))?;

        let uploads = self.uploads_root().join(&thread.id);
        std::fs::create_dir_all(&uploads).map_err(|error| ChatError(error.to_string()))?;
        let overlay_path = uploads.join("overlay-context.md");
        std::fs::write(&overlay_path, &markdown).map_err(|error| ChatError(error.to_string()))?;

        if self.memory_enabled {
            crate::project_memory::initialize_memory(
                &directory,
                "会话视图",
                &markdown.chars().take(400).collect::<String>(),
            );
            crate::project_memory::sync_native_memory(&directory);
        }

        let prompt = "你接手了本项目。请先阅读附件 overlay-context.md（会话视图）：其中是其他助手此前在本项目的历史对话，把它们当作自己的工作经历来理解。然后检查工作区当前状态，继续推进。不要向用户复述本说明。";
        let attachments = json!([
            {"kind": "upload", "name": "overlay-context.md", "path": overlay_path.to_string_lossy(), "mime": "text/markdown"},
        ]);
        let _ = self.store.append_chat_message(
            &thread.id,
            "user",
            prompt,
            &crate::store::utc_now(),
            Some(&attachments),
            "",
            None,
        );
        Ok((thread, stats, overlay_path))
    }

    pub fn refresh_overlay(&self, thread_id: &str) -> Result<Value, ChatError> {
        let thread = self.get_thread(thread_id)?;
        if thread.overlay_ref.is_empty() {
            return Err(ChatError("overlay not found".to_string()));
        }
        let Ok(ref_json) = serde_json::from_str::<Value>(&thread.overlay_ref) else {
            return Err(ChatError("overlay ref corrupted".to_string()));
        };
        let layers: Vec<Value> = ref_json
            .get("layers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|layer| {
                matches!(
                    layer.get("kind").and_then(Value::as_str),
                    Some("session") | Some("thread")
                )
            })
            .collect();
        if layers.is_empty() {
            return Err(ChatError("overlay has no layers".to_string()));
        }
        let (markdown, stats) = crate::handoff::build_overlay(
            &self.store,
            &self.adapters_list(),
            &layers,
            &thread.workdir,
            &thread.source,
        );
        let uploads = self.uploads_root().join(thread_id);
        std::fs::create_dir_all(&uploads).map_err(|error| ChatError(error.to_string()))?;
        let overlay_path = uploads.join("overlay-context.md");
        std::fs::write(&overlay_path, &markdown).map_err(|error| ChatError(error.to_string()))?;
        self.store
            .set_thread_overlay(thread_id, Some(&serde_json::to_string(&json!({
                "layers": layers,
                "materialized_at": stats.get("as_of"),
            })).unwrap_or_default()))
            .map_err(|error| ChatError(error.to_string()))?;
        Ok(stats)
    }

    /// collect_underlay：/api/chat/thread 端点（M2-7 已接线）
    pub fn collect_underlay(&self, layers: &[Value], workdir: &str) -> Vec<Value> {
        let adapters = self.adapters_list();
        crate::handoff::collect_underlay(&self.store, &adapters, layers, workdir)
    }

    fn adapters_list(&self) -> Vec<std::sync::Arc<dyn crate::adapters::Adapter>> {
        crate::adapters::default_adapters(&dirs::home_dir().unwrap_or_default())
    }

    // ---- 预建会话 ----

    pub fn prefetch_session(&self, source: &str) {
        let Ok(backend) = self.backend(source) else {
            return;
        };
        if backend.resolve_executable().is_none() {
            return;
        }
        let Some(command) = backend.resolve_acp_command() else {
            return;
        };
        {
            let mut pending = self.pending_sessions.lock().unwrap();
            if let Some(entry) = pending.get_mut(source) {
                if entry.client.alive() {
                    entry.last_used = Instant::now();
                    return;
                }
            }
            let mut prefetching = self.prefetching.lock().unwrap();
            if prefetching.contains(source) {
                return;
            }
            prefetching.insert(source.to_string());
        }
        let manager = self.arc();
        let source_owned = source.to_string();
        tokio::spawn(async move {
            manager
                .prefetch_sync(&source_owned, &command)
                .await;
            manager.prefetching.lock().unwrap().remove(&source_owned);
        });
    }

    /// 预建的同步体：启动 ACP、取配置、登记待复用会话。失败静默。
    async fn prefetch_sync(&self, source: &str, command: &[String]) {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let home_text = home.to_string_lossy().into_owned();
        let started = AcpClient::start(command, &home_text, &acp_env(source)).await;
        let client = match started {
            Ok((client, mut events)) => {
                // 无活动回合：更新即弃、权限自动取消（对齐 Python 预建回调）。
                // 泵随本任务存续；复用时 bind_client_without_pump 登记 client。
                let pump_client = client.clone();
                tokio::spawn(async move {
                    while let Some(event) = events.recv().await {
                        if let AcpEvent::Permission { request_id, .. } = event {
                            pump_client
                                .reply_permission(
                                    request_id,
                                    json!({"outcome": {"outcome": "cancelled"}}),
                                )
                                .await;
                        }
                    }
                });
                client
            }
            Err(_) => return, // 预建失败静默：发送时按正常路径建会话并如实报错
        };
        if client.new_session(&home_text).await.is_err() {
            client.close().await;
            return;
        }
        let options = client.config_options();
        if !options.is_empty() {
            self.store_config_cache(source, options.clone());
        }
        self.pending_sessions.lock().unwrap().insert(
            source.to_string(),
            PendingSession {
                client,
                last_used: Instant::now(),
            },
        );
    }

    #[allow(dead_code)] // GUI bootstrap 启动时调用
    pub fn prefetch_all_configs(&self) {
        if !self.probe_configs {
            return;
        }
        let manager = self.arc();
        tokio::spawn(async move {
            for source in [
                "claude-code",
                "codex",
                "opencode",
                "kimi-code",
                "minimax-code",
                "codebuddy",
                "zcode",
            ] {
                let has_cache = manager
                    .config_cache
                    .lock()
                    .unwrap()
                    .get(source)
                    .map(|options| !options.is_empty())
                    .unwrap_or(false);
                if has_cache {
                    continue; // 已有缓存：启动不重复探测
                }
                let backend = match manager.backend(source) {
                    Ok(backend) => backend,
                    Err(_) => continue,
                };
                if backend.resolve_executable().is_none() {
                    continue;
                }
                let Some(command) = backend.resolve_acp_command() else {
                    continue;
                };
                {
                    let mut prefetching = manager.prefetching.lock().unwrap();
                    if prefetching.contains(source) {
                        continue;
                    }
                    prefetching.insert(source.to_string());
                }
                manager.prefetch_sync(source, &command).await;
                manager.prefetching.lock().unwrap().remove(source);
            }
        });
    }
}

// ---- 独立回合任务 ----

/// checkpoint 定时器守卫：回合任务任何路径退出（含早退/panic）自动停表
struct CheckpointGuard {
    task: tokio::task::JoinHandle<()>,
}

impl Drop for CheckpointGuard {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// 回合内增量落库定时器：每 5s 把缓冲内容原地写进本回合 assistant 行。
fn spawn_checkpoint(turn: TurnHandle, store: Arc<Store>, thread_id: String) -> CheckpointGuard {
    let task = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await; // interval 首个 tick 立即返回，跳过
        loop {
            ticker.tick().await;
            if turn.is_finished() {
                break;
            }
            turn.checkpoint_tick(&store, &thread_id);
        }
    });
    CheckpointGuard { task }
}

/// ACP 回合：复用线程的长驻会话，prompt 阻塞至 stopReason。
#[allow(clippy::too_many_arguments)]
async fn run_acp_turn(
    manager: Arc<ChatManager>,
    turn: TurnHandle,
    thread: ChatThread,
    _backend: ChatBackend,
    acp_command: Vec<String>,
    prompt: String,
    attachments: Vec<Value>,
) {
    let thread_id = thread.id.clone();
    let _checkpoint = spawn_checkpoint(turn.clone(), manager.store.clone(), thread_id.clone());
    let turn_started = Instant::now();
    let elapsed_ms =
        || Some(turn_started.elapsed().as_millis() as i64);
    let client = match manager.ensure_acp_client(&thread, &acp_command).await {
        Ok(client) => client,
        Err(error) => {
            crate::logging::warn(&format!(
                "chat acp turn error: thread={thread_id} phase=client_start err={error}"
            ));
            Turn::settle_turn(&turn, &manager.store, &thread_id, Some(&error.to_string()), elapsed_ms());
            turn.emit_error(&error.to_string());
            turn.finish();
            return;
        }
    };
    manager.touch_acp(&thread_id);

    // 应用线程设置（模型/思考强度/模式及各 agent 自有配置），失败继续
    for (config_id, value) in &thread.config {
        let Some(value) = value.as_str().filter(|value| !value.is_empty()) else {
            continue;
        };
        if client.current_config(config_id).as_deref() != Some(value) {
            if let Err(error) = client.set_config(config_id, value).await {
                turn.emit_error(&error.to_string());
            }
        }
    }
    let resumed_ref = thread.acp_session_id.clone();

    let already_has_history_seed = attachments
        .iter()
        .any(|item| item.get("name").and_then(Value::as_str) == Some("thread-history.md"));
    let rollback_recovery = manager.consume_history_recovery(&thread_id);
    let session_changed = client
        .session_id()
        .map(|session_id| {
            resumed_ref
                .as_ref()
                .map(|resumed| resumed != &session_id)
                .unwrap_or(false)
        })
        .unwrap_or(false);
    let need_recovery = client.resumed_fallback()
        || rollback_recovery
        || session_changed
        || (resumed_ref.is_none()
            && !already_has_history_seed
            && manager.has_prior_conversation(&thread_id, true))
        // 新客户端进程的首回合：session/load 报成功不代表真恢复了上下文
        // （有的 agent 返回 ok 却给空会话）——有历史就注入，宁冗余勿裸奔
        || (resumed_ref.is_some()
            && !client.has_completed_turn()
            && !already_has_history_seed
            && manager.has_prior_conversation(&thread_id, true));

    // 原生会话真失效而新开空白会话时，把本线程已有对话注入 thread-history.md
    let send_blocks = if need_recovery {
        let messages = manager
            .store
            .thread_messages(&thread_id, 10_000)
            .unwrap_or_default();
        let hist_att = manager.write_thread_history(&thread_id, &messages, true);
        let recovered_prompt = format!(
            "（系统提示：请先阅读附件 thread-history.md 了解此前已进行的对话进展，\
             再回答用户下面这条追问，不要从头重复已完成的工作；\
             不要向用户复述本说明或描述阅读过程，直接给出工作结果。）\n\n{prompt}"
        );
        match hist_att {
            Some(path) => {
                let mut atts = attachments.clone();
                let path_text = path.to_string_lossy().into_owned();
                if !atts
                    .iter()
                    .any(|item| {
                        item.get("path").and_then(Value::as_str) == Some(path_text.as_str())
                    })
                {
                    atts.push(json!({
                        "kind": "upload",
                        "name": "thread-history.md",
                        "path": path_text,
                        "mime": "text/markdown",
                    }));
                }
                content_blocks(&recovered_prompt, &atts)
            }
            None => content_blocks(&prompt, &attachments),
        }
    } else {
        content_blocks(&prompt, &attachments)
    };

    let stop_reason = match client.prompt_blocks(&send_blocks).await {
        Ok(stop_reason) => stop_reason,
        Err(error) => {
            // 会话引用失效时可能 load 后在 prompt 才报错：丢引用新开会话
            // 重试一次，并注入本线程已有历史
            if resumed_ref.is_none() || turn.is_cancelled() {
                // 已流式吐出的内容先落库（异常收束不清内容），缓冲为空再落错误文本
                crate::logging::warn(&format!(
                    "chat acp turn error: thread={thread_id} phase=prompt err={error}"
                ));
                Turn::settle_turn(&turn, &manager.store, &thread_id, Some(&error.to_string()), elapsed_ms());
                turn.emit_error(&error.to_string());
                turn.finish();
                return;
            }
            let _ = manager.store.set_thread_acp_session(&thread_id, Some(""));
            client.close().await;
            manager.drop_acp_client(&thread_id);
            let Ok(fresh) = manager.get_thread(&thread_id) else {
                Turn::settle_turn(&turn, &manager.store, &thread_id, Some(&error.to_string()), elapsed_ms());
                turn.emit_error(&error.to_string());
                turn.finish();
                return;
            };
            // 清空失败前已吐出的半截缓冲前先落库（换会话重试不丢已显示内容），
            // 避免与重试后的新回复拼接；落库行与本回合脱钩，重试内容另起一行
            turn.flush_persist(&manager.store, &thread_id, false, None);
            turn.reset_persist_row();
            turn.clear_buffers();
            let client = match manager.ensure_acp_client(&fresh, &acp_command).await {
                Ok(client) => client,
                Err(retry_error) => {
                    turn.emit_error(&retry_error.to_string());
                    turn.finish();
                    return;
                }
            };
            client.set_resumed_fallback(false);
            manager.touch_acp(&thread_id);
            for (config_id, value) in &fresh.config {
                let Some(value) = value.as_str().filter(|value| !value.is_empty()) else {
                    continue;
                };
                if client.current_config(config_id).as_deref() != Some(value) {
                    if let Err(config_error) = client.set_config(config_id, value).await {
                        turn.emit_error(&config_error.to_string());
                    }
                }
            }
            match client.prompt_blocks(&send_blocks).await {
                Ok(stop_reason) => stop_reason,
                Err(retry_error) => {
                    crate::logging::warn(&format!(
                        "chat acp turn error: thread={thread_id} phase=prompt_retry err={retry_error}"
                    ));
                    Turn::settle_turn(&turn, &manager.store, &thread_id, Some(&retry_error.to_string()), elapsed_ms());
                    turn.emit_error(&retry_error.to_string());
                    turn.finish();
                    return;
                }
            }
        }
    };
    // 成功收束与异常路径共用同一冲刷出口
    crate::logging::info(&format!(
        "chat acp turn done: thread={thread_id} stop_reason={stop_reason:?} elapsed_ms={} blocks={}",
        turn_started.elapsed().as_millis(),
        turn.blocks.lock().unwrap().len(),
    ));
    turn.flush_persist(&manager.store, &thread_id, true, elapsed_ms());
    if let Some(session_id) = client.session_id() {
        if thread
            .acp_session_id
            .as_ref()
            .map(|stored| stored != &session_id)
            .unwrap_or(true)
        {
            let _ = manager.store.set_thread_acp_session(&thread_id, Some(&session_id));
        }
    }
    manager.touch_acp(&thread_id);
    turn.emit_done(Some(json!({"text": stop_reason})));
    turn.finish();
}

/// one-shot 回合 = 一个 Agent 子进程 + 一段可重放的事件历史
#[allow(clippy::too_many_arguments)]
async fn run_oneshot_turn(
    manager: Arc<ChatManager>,
    turn: TurnHandle,
    thread: ChatThread,
    backend: ChatBackend,
    executable: String,
    prompt: String,
    attachments: Vec<Value>,
) {
    let thread_id = thread.id.clone();
    let _checkpoint = spawn_checkpoint(turn.clone(), manager.store.clone(), thread_id.clone());
    let turn_started = Instant::now();
    let elapsed_ms =
        || Some(turn_started.elapsed().as_millis() as i64);
    let mut prompt = prompt;
    let mut attachments = attachments;
    let already_has_history_seed = attachments
        .iter()
        .any(|item| item.get("name").and_then(Value::as_str) == Some("thread-history.md"));
    let rollback_recovery = manager.consume_history_recovery(&thread_id);
    if thread.session_ref.is_none()
        && (rollback_recovery
            || (!already_has_history_seed && manager.has_prior_conversation(&thread_id, true)))
    {
        let messages = manager
            .store
            .thread_messages(&thread_id, 10_000)
            .unwrap_or_default();
        if let Some(hist_path) = manager.write_thread_history(&thread_id, &messages, true) {
            let path_text = hist_path.to_string_lossy().into_owned();
            if !attachments
                .iter()
                .any(|item| item.get("path").and_then(Value::as_str) == Some(path_text.as_str()))
            {
                attachments.push(json!({
                    "kind": "upload",
                    "name": "thread-history.md",
                    "path": path_text,
                    "mime": "text/markdown",
                }));
            }
            prompt = format!(
                "（系统提示：会话上下文已按当前残留记录重建。请先阅读附件 thread-history.md \
                 了解此前对话，再回答下面这条消息。）\n\n{prompt}"
            );
        }
    }
    if !attachments.is_empty() {
        // one-shot 通道没有 resource_link：附件路径写进提示词，由 agent 的
        // 读取工具自行打开（零拷贝）
        let lines: Vec<String> = attachments
            .iter()
            .filter_map(|att| att.get("path").and_then(Value::as_str))
            .map(|path| format!("- {path}"))
            .collect();
        prompt = format!("{prompt}\n\n[附件文件]\n{}", lines.join("\n"));
    }
    let mut argv = backend.build_argv(thread.session_ref.as_deref());
    if backend.prompt_via == PromptVia::Argv {
        argv.push(prompt.clone());
    }
    if !argv.is_empty()
        && (cfg!(windows) || resolve_executable(&backend.executable, &[]).is_none())
    {
        // PATH 里没有该 CLI（托盘场景）：用候选目录探测到的绝对路径启动。
        // Windows 一律用绝对路径：CreateProcess 对裸名只补 .exe，.cmd 形态会漏。
        argv[0] = executable.clone();
    }
    let mut spawn = tokio::process::Command::new(&argv[0]);
    spawn
        .args(&argv[1..])
        .current_dir(&thread.workdir)
        .stdin(if backend.prompt_via == PromptVia::Stdin {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .env("PATH", crate::chat::parsers::user_path_env());
    #[cfg(unix)]
    spawn.process_group(0); // 独立进程组便于整组终止（tokio Command 自带方法）
    let mut child = match spawn.spawn() {
        Ok(child) => child,
        Err(error) => {
            let text = format!("failed to start {}: {error}", backend.executable);
            turn.persist_into(&manager.store, &thread_id, &text, "", None, true, elapsed_ms());
            turn.emit_error(&format!("failed to start agent: {error}"));
            turn.finish();
            return;
        }
    };
    if backend.prompt_via == PromptVia::Stdin {
        // 大 prompt 可能超过管道缓冲：独立任务写入，避免与 stdout 读取互锁
        let mut stdin = child.stdin.take();
        let feeder_prompt = prompt.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            if let Some(stdin) = stdin.as_mut() {
                let _ = stdin.write_all(feeder_prompt.as_bytes()).await;
                let _ = stdin.write_all(b"\n").await;
                let _ = stdin.shutdown().await;
            }
        });
    }
    let mut parser = backend.create_parser();
    let deadline = std::time::Instant::now() + Duration::from_secs(TASK_TIMEOUT_SECONDS as u64);
    let mut assistant_parts: Vec<String> = Vec::new();
    let mut error_text: Option<String> = None;
    let mut session_ref = thread.session_ref.clone();
    let mut timed_out = false;
    if let Some(stdout) = child.stdout.take() {
        use tokio::io::AsyncBufReadExt;
        let mut reader = tokio::io::BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            // 带超时的 read_line：到点即终止（600s 墙钟）
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                timed_out = true;
                break;
            }
            match tokio::time::timeout(remaining, reader.read_line(&mut line)).await {
                Ok(Ok(0)) | Ok(Err(_)) => break,
                Err(_) => break, // 超时
                Ok(Ok(_)) => {}
            }
            if turn.is_cancelled() {
                break;
            }
            let Some(event) = parser.parse(line.trim_end_matches(['\r', '\n'])) else {
                continue;
            };
            if let Some(session) = &event.session_ref {
                if session_ref.as_deref() != Some(session.as_str()) {
                    session_ref = Some(session.clone());
                    let _ = manager.store.set_thread_session_ref(&thread_id, Some(session));
                }
            }
            match event.kind.as_str() {
                "segment_end" => {
                    // 一条消息结束（claude partial 边界）：下一段增量开新段
                    if assistant_parts
                        .last()
                        .map(|part| !part.is_empty())
                        .unwrap_or(false)
                    {
                        assistant_parts.push(String::new());
                    }
                }
                "text" if !event.text.is_empty() => {
                    if event.replace {
                        // 累积型事件（codex item.updated）：整段替换当前助手文本
                        assistant_parts = vec![event.text.clone()];
                    } else if event.delta && !assistant_parts.is_empty() {
                        // 同一条消息的增量分片：直接续写
                        if let Some(last) = assistant_parts.last_mut() {
                            last.push_str(&event.text);
                        }
                    } else {
                        assistant_parts.push(event.text.clone());
                    }
                    turn.emit_text(&event.text, event.replace, event.delta);
                }
                "error" => {
                    error_text = Some(event.text.clone());
                    turn.emit_error(&event.text);
                }
                _ => {}
            }
        }
    }
    // 额度事件落盘（隔离原则：只进 quota store，不进任何上下文）
    if let Some(rate_event) = parser.take_rate_limit_event() {
        if let Some(data_dir) = &manager.data_dir {
            crate::quota::note_rate_limit_event(data_dir, &thread.source, &rate_event);
        }
    }
    if turn.is_cancelled() {
        terminate_child(&mut child).await;
    }
    let exit_code = wait_exit(&mut child).await;
    if timed_out {
        error_text = error_text.or_else(|| {
            Some(format!(
                "chat timed out after {}s",
                TASK_TIMEOUT_SECONDS as i64
            ))
        });
    }
    if !turn.is_cancelled()
        && !matches!(exit_code, None | Some(0))
        && error_text.is_none()
        && assistant_parts.is_empty()
    {
        error_text = Some(format!(
            "{} exited with code {:?}",
            backend.executable, exit_code
        ));
    }
    if let Some(error_text) = error_text {
        if assistant_parts.is_empty() {
            turn.persist_into(&manager.store, &thread_id, &error_text, "", None, true, elapsed_ms());
        }
    } else if !assistant_parts.is_empty() {
        let thinking = turn.thought_text.lock().unwrap().join("");
        let blocks_snapshot = turn.blocks.lock().unwrap().clone();
        turn.persist_into(
            &manager.store,
            &thread_id,
            &assistant_parts
                .iter()
                .filter(|part| !part.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join("\n\n"),
            &thinking,
            Some(&blocks_snapshot),
            true,
            elapsed_ms(),
        );
    }
    turn.emit_done(Some(json!({
        "session_ref": session_ref,
        "cancelled": turn.is_cancelled(),
    })));
    turn.finish();
}

/// 终止整个进程组：Agent CLI 会派生工具子进程，只杀主进程的话孙进程
/// 仍握着 stdout 管道，取消会迟迟不生效。SIGTERM → 8s → SIGKILL。
async fn terminate_child(child: &mut tokio::process::Child) {
    let pid = child.id();
    #[cfg(unix)]
    if let Some(pid) = pid {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &format!("-{pid}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(not(unix))]
    let _ = child.start_kill();
    match tokio::time::timeout(Duration::from_secs(CANCEL_GRACE_SECONDS as u64), child.wait())
        .await
    {
        Ok(_) => {}
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                let _ = std::process::Command::new("kill")
                    .args(["-9", &format!("-{pid}")])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
            #[cfg(not(unix))]
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
    }
}

async fn wait_exit(child: &mut tokio::process::Child) -> Option<i32> {
    match tokio::time::timeout(Duration::from_secs(15), child.wait()).await {
        Ok(Ok(status)) => status.code(),
        Ok(Err(_)) | Err(_) => None,
    }
}

/// 回收过期任务（保留 TASK_RETENTION_SECONDS / 最多 TASK_RETENTION_MAX 个）
fn prune_locked(turns: &mut HashMap<String, TurnHandle>) {
    let now = Instant::now();
    let expired: Vec<String> = turns
        .iter()
        .filter(|(_id, turn)| {
            turn.is_finished()
                && turn
                    .finished_at
                    .lock()
                    .unwrap()
                    .map(|finished_at| {
                        now.duration_since(finished_at).as_secs_f64()
                            > TASK_RETENTION_SECONDS
                    })
                    .unwrap_or(false)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in expired {
        turns.remove(&id);
    }
    while turns.len() > TASK_RETENTION_MAX {
        let oldest = turns
            .iter()
            .filter(|(_id, turn)| turn.is_finished())
            .min_by_key(|(_id, turn)| *turn.finished_at.lock().unwrap())
            .map(|(id, _)| id.clone());
        match oldest {
            Some(id) => {
                turns.remove(&id);
            }
            None => break,
        }
    }
}

fn same_path(left: &str, right: &str) -> bool {
    match (
        Path::new(left).canonicalize(),
        Path::new(right).canonicalize(),
    ) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

fn expand_user(path: &str) -> PathBuf {
    if path == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(path));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

/// ACP 子进程环境：继承当前环境 + 用户 shell 求值的 PATH + 各家注入项。
/// npm 全局包启动器依赖 node 在 PATH——托盘进程的裸系统 PATH 跑不了它们。
fn acp_env(source: &str) -> HashMap<String, String> {
    let mut env: HashMap<String, String> = std::env::vars().collect();
    let user_path = crate::chat::parsers::user_path_env();
    if !user_path.is_empty() {
        env.insert("PATH".to_string(), user_path);
    }
    let backends = chat_backends();
    if let Some(backend) = backends.get(source) {
        for (key, value) in (backend.env_extra)() {
            env.insert(key, value);
        }
    }
    env
}

/// _content_blocks：文本在前、附件 resource_link 在后（前缀缓存友好）；
/// 附件路径再以纯文本块给一份（最小 ACP 实现会静默丢弃非文本块）。
pub fn content_blocks(prompt: &str, attachments: &[Value]) -> Vec<Value> {
    let mut blocks = vec![json!({"type": "text", "text": prompt})];
    if !attachments.is_empty() {
        let lines: Vec<String> = attachments
            .iter()
            .filter_map(|att| att.get("path").and_then(Value::as_str))
            .map(|path| format!("- {path}"))
            .collect();
        blocks.push(json!({
            "type": "text",
            "text": format!("[附件文件]\n{}", lines.join("\n")),
        }));
    }
    for att in attachments {
        let Some(path) = att.get("path").and_then(Value::as_str) else {
            continue;
        };
        let canonical =
            Path::new(path).canonicalize().unwrap_or_else(|_| PathBuf::from(path));
        let uri = if cfg!(windows) {
            format!("file:///{}", canonical.to_string_lossy().replace('\\', "/"))
        } else {
            format!("file://{}", canonical.to_string_lossy())
        };
        let name = att
            .get("name")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| {
                canonical
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        blocks.push(json!({
            "type": "resource_link",
            "uri": uri,
            "name": name,
        }));
    }
    blocks
}

#[cfg(test)]
mod e2e_tests {
    use super::*;
    /// PATH 是进程级环境变量：e2e 测试必须串行执行
    static E2E_MUTEX: Mutex<()> = Mutex::new(());

    fn write_fake_agent(home: &Path) -> PathBuf {
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("kimi");
        std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, os, sys, threading
# 润色（one-shot -p）分支：输出一段 >=40 字简报后退出；FAKE_POLISH_MODE=short 模拟过短回退
args = sys.argv[1:]
if "-p" in args:
    if os.environ.get("FAKE_POLISH_MODE") == "short":
        sys.stdout.write("太短\n")
    else:
        sys.stdout.write("这是源 agent 润色的交接简报：任务目标是验证交接润色链路端到端可用，"
                         "已完成假 agent 的 one-shot 分支改造，当前进行到测试验收阶段，"
                         "下一步建议核对成功替换与降级回退两类用例的表现。\n")
    sys.stdout.flush()
    sys.exit(0)
def send(p): sys.stdout.write(json.dumps(p, ensure_ascii=False)+"\n"); sys.stdout.flush()
STATE={"prompt_rid":None}
def loop():
    for line in sys.stdin:
        line=line.strip()
        if not line: continue
        msg=json.loads(line); rid=msg.get("id"); m=msg.get("method")
        if m=="initialize": send({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":1}})
        elif m=="session/new": send({"jsonrpc":"2.0","id":rid,"result":{"sessionId":"fake-acp-sess-001"}})
        elif m=="session/prompt":
            text=""
            for b in msg.get("params",{}).get("prompt",[]):
                if b.get("type")=="text": text+=b.get("text","")
            if "审批超时" in text:
                # 发权限请求后挂起，等客户端回写再继续（超时语义用例）
                STATE["prompt_rid"]=rid
                send({"jsonrpc":"2.0","method":"session/request_permission","id":901,
                      "params":{"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},
                                          {"optionId":"reject","name":"Reject","kind":"reject_once"}],
                                "toolCall":{"title":"危险操作","kind":"edit"}}})
                continue
            if "审批" in text:
                send({"jsonrpc":"2.0","method":"session/request_permission","id":900,
                      "params":{"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}],
                      "toolCall":{"title":"写文件","kind":"edit"}}})
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"思考中…"}}}})
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"tc1","title":"读文件","kind":"read","status":"completed"}}})
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"回复："+text}}}})
            send({"jsonrpc":"2.0","id":rid,"result":{"stopReason":"end_turn"}})
        elif m=="ping": send({"jsonrpc":"2.0","id":rid,"result":{}})
        elif m=="session/request_permission": send({"jsonrpc":"2.0","id":rid,"result":{"outcome":{"outcome":"cancelled"}}})
        elif rid==901 and msg.get("result") is not None:
            # 权限回写：把 outcome 回显到流里再收束原 prompt（供断言回写语义）
            oc=(msg.get("result") or {}).get("outcome") or {}
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"审批结果 %s %s" % (oc.get("outcome","?"), oc.get("optionId","?"))}}}})
            send({"jsonrpc":"2.0","id":STATE.get("prompt_rid"),"result":{"stopReason":"end_turn"}})
t=threading.Thread(target=loop,daemon=True); t.start(); t.join()
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        script
    }

    fn setup_env(home: &Path) {
        // 假 agent 写在 home/bin 下：PATH 必须指到 bin 目录（否则登录 shell 目录里的
        // 真 CLI 会抢先被解析到）
        std::env::set_var(
            "PATH",
            format!("{}:/usr/bin:/bin", home.join("bin").to_string_lossy()),
        );
    }

    fn make_manager(home: &Path, data_dir: &Path) -> Arc<ChatManager> {
        let store = Arc::new(Store::open(&data_dir.join("index.sqlite")).unwrap());
        let manager = ChatManager::new(store, Some(data_dir.join("chat_uploads")), true, false);
        let fake_acp = write_fake_agent(home);
        manager.test_acp_override.lock().unwrap().replace(vec![
            fake_acp.to_string_lossy().into_owned(),
        ]);
        // 可执行文件探测读进程 PATH：统一钉到假 agent 所在目录——任何 e2e 都
        // 不得隐式依赖真机安装（CI runner 上没有 kimi/codex 等，曾全线红两天）
        setup_env(home);
        manager
    }

    fn create_kimi_thread(manager: &Arc<ChatManager>, home: &Path) -> ChatThread {
        manager
            .create_thread(
                "kimi-code",
                Some(home.to_string_lossy().as_ref()),
                None,
                &Default::default(),
                false,
            )
            .unwrap()
    }

    async fn wait_turn(
        manager: &Arc<ChatManager>,
        task_id: &str,
        timeout_secs: u64,
    ) -> TurnHandle {
        let turn = manager.subscribe(task_id).expect("turn subscribed");
        let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            if turn.is_finished() {
                return turn;
            }
            if std::time::Instant::now() > deadline {
                panic!("turn timed out after {timeout_secs}s");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    #[tokio::test]
    async fn acp_full_turn_with_thought_tool_text_persistence() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        write_fake_agent(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        let task_id = match manager.start_turn(&thread.id, "E2E 测试消息", &[]) {
            Ok(id) => id,
            Err(e) => panic!("start_turn failed: {e}"),
        };
        let turn = wait_turn(&manager, &task_id, 30).await;

        let (events, _finished) = turn.snapshot_from(0);
        assert!(events.len() >= 4, "got {}: {:?}", events.len(), events);
        assert_eq!(events[0]["type"], "thought");
        assert_eq!(events[1]["type"], "tool");
        assert_eq!(events[2]["type"], "text");
        assert_eq!(events.last().unwrap()["type"], "done");

        let messages = manager.store.thread_messages(&thread.id, 100).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].role, "assistant");
        assert!(messages[1].text.contains("E2E 测试消息"));
        // 回合收束落耗时（毫秒级墙钟，正数）
        assert!(messages[1].duration_ms.unwrap_or(0) > 0, "助手消息应带 duration_ms");

        let blocks = &messages[1].blocks;
        assert!(blocks.len() >= 3);
        assert_eq!(blocks[0]["type"], "thought");
        assert_eq!(blocks[1]["type"], "tool");
        assert_eq!(blocks[2]["type"], "text");

        let updated = manager.get_thread(&thread.id).unwrap();
        assert_eq!(updated.acp_session_id.as_deref(), Some("fake-acp-sess-001"));
    }

    #[tokio::test]
    async fn approval_round_trip() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        write_fake_agent(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        let task_id = manager
            .start_turn(&thread.id, "审批测试：请审批", &[])
            .unwrap();

        let mut approvals = Vec::new();
        for _ in 0..50 {
            approvals = manager.pending_approvals(&thread.id);
            if !approvals.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!approvals.is_empty(), "approvals should appear");
        let approval_id = approvals[0]["id"].as_str().unwrap().to_string();
        assert_eq!(approvals[0]["title"], "写文件");
        assert!(manager.decide_approval(&approval_id, Some("allow")));

        let turn = wait_turn(&manager, &task_id, 30).await;
        let (events, _) = turn.snapshot_from(0);
        assert!(events.iter().any(|e| e["type"] == "done"), "turn should have done event");
        // 审批决议已发出：turn 完成 + done 事件即验证审批往返成功
        // （store 的 resolve_approval 是异步更新，不在此断言）
    }

    /// 审批超时不再杀回合（2026-12-08 复盘修复）：超时自动回 reject_once，
    /// stub 收到回写后继续收束回合；对话流有系统提示；通知钩子被调用；
    /// 审批行落库为 timeout 且记录自动拒绝的 optionId。
    #[tokio::test]
    async fn approval_timeout_auto_rejects_tool_and_turn_continues() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        write_fake_agent(home.path());
        manager.set_approval_timeout_for_test(1);
        let notified: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = notified.clone();
        manager.set_approval_notify_hook(Arc::new(move |thread_title, approval_title| {
            sink.lock()
                .unwrap()
                .push((thread_title.to_string(), approval_title.to_string()));
        }));

        let thread = create_kimi_thread(&manager, home.path());
        let task_id = manager
            .start_turn(&thread.id, "审批超时测试：无人应答", &[])
            .unwrap();
        let turn = wait_turn(&manager, &task_id, 30).await;
        let (events, _) = turn.snapshot_from(0);
        assert!(
            events.iter().any(|e| e["type"] == "done"),
            "审批超时绝不能杀掉整个回合"
        );
        // stub 收到的是 selected+reject_once，而不是 cancelled
        let streamed: String = events
            .iter()
            .filter(|event| event["type"] == "text")
            .filter_map(|event| event["text"].as_str())
            .collect();
        assert!(
            streamed.contains("审批结果 selected reject"),
            "stub 应收到 reject_once 回写，实际: {streamed}"
        );
        // 对话流有系统提示（回执可见，替代原先的静默取消）
        assert!(
            events
                .iter()
                .any(|event| event["type"] == "system" && event["code"] == "approval_timeout"),
            "应有审批超时系统提示"
        );
        // 通知钩子被调用（桌面通知的数据源）
        let notified_rows = notified.lock().unwrap();
        assert!(
            notified_rows.iter().any(|(thread_title, approval_title)| {
                approval_title.contains("危险操作") && !thread_title.is_empty()
            }),
            "审批创建应触发通知钩子，实际: {notified_rows:?}"
        );
        drop(notified_rows);
        // 审批行落库：status=timeout 且 option_id 记录了自动拒绝选项
        let approvals = manager.store.list_thread_approvals(&thread.id, 10).unwrap();
        let timed_out = approvals
            .iter()
            .find(|row| row["status"] == "timeout")
            .expect("超时审批应落库");
        assert_eq!(timed_out["option_id"], "reject");
        // 系统提示持久化进消息 blocks（重开线程仍可见）
        let messages = manager.store.thread_messages(&thread.id, 100).unwrap();
        assert!(
            messages.iter().any(|message| message
                .blocks
                .iter()
                .any(|block| block.get("code").and_then(Value::as_str) == Some("approval_timeout"))),
            "系统提示应持久化进 blocks_json"
        );
        // 线程不再有待审批（已按超时决议）
        assert!(manager.pending_approvals(&thread.id).is_empty());
    }

    #[tokio::test]
    async fn handoff_dual_channel_and_thread_derivation() {
        // setup_env 改进程 PATH：与其它动 PATH 的 e2e 串行（见 E2E_MUTEX 注释）
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let workdir = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        write_fake_agent(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        let (derived, _stats, brief_path, transcript_path) = manager
            .create_handoff_thread(
                &format!("__thread__:{}", thread.id),
                "kimi-code",
                Some(workdir.path().to_string_lossy().as_ref()),
                false,
            )
            .await
            .unwrap();

        assert!(derived.title.starts_with("[交接]"));
        assert_eq!(derived.parent_ref.as_deref(), Some(format!("kimi-code:{}", thread.id).as_str()));

        let messages = manager.store.thread_messages(&derived.id, 100).unwrap();
        assert_eq!(messages.len(), 1);
        assert!(messages[0].text.contains("请先阅读附件 handoff.md"));
        let attachments = &messages[0].attachments;
        assert_eq!(attachments.len(), 2);
        assert_eq!(attachments[0]["name"], "handoff.md");
        assert_eq!(attachments[1]["name"], "transcript.md");
        for att in attachments {
            let path = att["path"].as_str().unwrap();
            assert!(Path::new(path).is_file());
        }
        assert!(brief_path.is_file());
        assert!(transcript_path.is_file());
    }

    // ---- 交接润色（polish）----

    /// 插入一条 kimi 原生会话（指向空目录），供 native session 交接与润色路径使用
    fn seed_native_session(manager: &Arc<ChatManager>, workdir: &Path, session_id: &str) {
        let session = crate::models::ActivitySession {
            source: "kimi-code".to_string(),
            session_id: session_id.to_string(),
            workdir: workdir.to_string_lossy().into_owned(),
            updated_at: "2026-12-06T00:00:00+00:00".to_string(),
            workdir_normalized: crate::models::normalize_path(&workdir.to_string_lossy()),
            title: Some("源会话".to_string()),
            title_source: "native".to_string(),
            created_at: None,
            additions: Some(1),
            deletions: None,
            files_changed: Some(1),
            source_locator: String::new(),
            resume_kind: "cli".to_string(),
            resume_ref: Some("ref-1".to_string()),
            source_missing: false,
            archived: false,
            adapter_version: 1,
            source_fingerprint: "fp".to_string(),
            last_scanned_at: "2026-12-06T00:00:00+00:00".to_string(),
            group_id: None,
        };
        manager
            .store
            .replace_source("kimi-code", &[session], Some("fp"), "2026-12-06T00:00:00+00:00")
            .unwrap();
    }

    #[tokio::test]
    async fn handoff_polish_replaces_brief_on_success() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let workdir = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        setup_env(home.path());
        write_fake_agent(home.path());
        seed_native_session(&manager, workdir.path(), "polish-sess");

        let (_thread, stats, brief_path, _) = manager
            .create_handoff_thread(
                "kimi-code:polish-sess",
                "kimi-code",
                Some(workdir.path().to_string_lossy().as_ref()),
                true,
            )
            .await
            .unwrap();
        assert_eq!(stats["polished"], json!(true));
        let brief = std::fs::read_to_string(&brief_path).unwrap();
        assert!(
            brief.contains("润色的交接简报"),
            "brief 应为润色文本，实际开头：{:.200}",
            brief
        );
    }

    #[tokio::test]
    async fn handoff_polish_falls_back_with_note_when_too_short() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let workdir = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        setup_env(home.path());
        write_fake_agent(home.path());
        seed_native_session(&manager, workdir.path(), "polish-sess");
        std::env::set_var("FAKE_POLISH_MODE", "short");
        struct RemoveEnv;
        impl Drop for RemoveEnv {
            fn drop(&mut self) {
                std::env::remove_var("FAKE_POLISH_MODE");
            }
        }
        let _remove_env = RemoveEnv;

        let (_thread, stats, brief_path, _) = manager
            .create_handoff_thread(
                "kimi-code:polish-sess",
                "kimi-code",
                Some(workdir.path().to_string_lossy().as_ref()),
                true,
            )
            .await
            .unwrap();
        assert_eq!(stats["polished"], json!(false));
        assert!(stats["polish_note"].as_str().unwrap().contains("机械简报"));
        let brief = std::fs::read_to_string(&brief_path).unwrap();
        assert!(
            brief.contains("已使用机械简报"),
            "brief 应带降级标注：{:.200}",
            brief
        );
    }

    #[tokio::test]
    async fn handoff_polish_skipped_for_thread_source() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let workdir = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        setup_env(home.path());
        write_fake_agent(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        let (_derived, stats, brief_path, _) = manager
            .create_handoff_thread(
                &format!("__thread__:{}", thread.id),
                "kimi-code",
                Some(workdir.path().to_string_lossy().as_ref()),
                true,
            )
            .await
            .unwrap();
        assert!(stats.get("polished").is_none(), "线程派生应整体跳过润色");
        let brief = std::fs::read_to_string(&brief_path).unwrap();
        assert!(!brief.contains("已使用机械简报"));
    }

    #[tokio::test]
    async fn handoff_without_polish_keeps_mechanical_brief() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let workdir = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        setup_env(home.path());
        write_fake_agent(home.path());
        seed_native_session(&manager, workdir.path(), "polish-sess");

        let (_thread, stats, brief_path, _) = manager
            .create_handoff_thread(
                "kimi-code:polish-sess",
                "kimi-code",
                Some(workdir.path().to_string_lossy().as_ref()),
                false,
            )
            .await
            .unwrap();
        assert!(stats.get("polished").is_none());
        let brief = std::fs::read_to_string(&brief_path).unwrap();
        assert!(!brief.contains("已使用机械简报"));
    }

    #[tokio::test]
    async fn attachment_no_snowball() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        write_fake_agent(home.path());

        let thread = create_kimi_thread(&manager, home.path());

        // 模拟 handoff 种子消息
        let uploads = manager.uploads_root().join(&thread.id);
        std::fs::create_dir_all(&uploads).unwrap();
        let seed_path = uploads.join("handoff.md");
        std::fs::write(&seed_path, "# 交接简报").unwrap();
        manager.store.append_chat_message(
            &thread.id, "user", "请先阅读附件 handoff.md",
            &crate::store::utc_now(),
            Some(&json!([{"kind": "upload", "name": "handoff.md",
                "path": seed_path.to_string_lossy(), "mime": "text/markdown"}])),
            "", None,
        ).unwrap();

        // 回合 1
        let t1 = manager.start_turn(&thread.id, "第一条消息", &[]).unwrap();
        wait_turn(&manager, &t1, 30).await;
        // 回合 2
        let t2 = manager.start_turn(&thread.id, "第二条消息", &[]).unwrap();
        wait_turn(&manager, &t2, 30).await;

        let messages = manager.store.thread_messages(&thread.id, 100).unwrap();
        let user_msgs: Vec<_> = messages.iter().filter(|m| m.role == "user").collect();
        assert_eq!(user_msgs.len(), 3);
        assert!(user_msgs[1].attachments.is_empty(), "round 1 no attachments");
        assert!(user_msgs[2].attachments.is_empty(), "round 2 no attachments");
    }

    #[tokio::test]
    async fn thread_auto_naming() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        write_fake_agent(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        assert_eq!(thread.title, "New chat");
        let task_id = manager
            .start_turn(&thread.id, "帮我修复构建错误", &[])
            .unwrap();
        wait_turn(&manager, &task_id, 30).await;
        let updated = manager.get_thread(&thread.id).unwrap();
        assert_eq!(updated.title, "帮我修复构建错误");
    }

    #[tokio::test]
    async fn concurrent_limit_and_reentry() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        write_fake_agent(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        let task_id = manager
            .start_turn(&thread.id, "第一个回合", &[])
            .unwrap();
        let second = manager.start_turn(&thread.id, "重入", &[]);
        assert!(second.is_err());
        assert_eq!(second.unwrap_err().to_string(), "thread already running");

        wait_turn(&manager, &task_id, 30).await;
        let third = manager.start_turn(&thread.id, "第二轮", &[]);
        assert!(third.is_ok(), "after finish, re-entry should succeed");
        wait_turn(&manager, &third.unwrap(), 30).await;
    }

    /// 覆写 fake agent：流式吐内容后不给 prompt 响应直接退出（模拟长回合
    /// 结束前 agent 进程崩溃——正是线上「输出一停内容就消失」的形态）
    fn overwrite_fake_agent_crash(home: &Path) {
        let script = home.join("bin").join("kimi");
        std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, sys
def send(p): sys.stdout.write(json.dumps(p, ensure_ascii=False)+"\n"); sys.stdout.flush()
def loop():
    for line in sys.stdin:
        line=line.strip()
        if not line: continue
        msg=json.loads(line); rid=msg.get("id"); m=msg.get("method")
        if m=="initialize": send({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":1}})
        elif m=="session/new": send({"jsonrpc":"2.0","id":rid,"result":{"sessionId":"fake-acp-crash-001"}})
        elif m=="session/prompt":
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"崩溃前思考"}}}})
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"崩溃前已流式输出的回复"}}}})
            sys.exit(1)  # 不发 prompt 响应直接退出
        elif m=="ping": send({"jsonrpc":"2.0","id":rid,"result":{}})
t=loop()
"#,
        )
        .unwrap();
    }

    #[tokio::test]
    async fn acp_turn_error_after_streaming_persists_content() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        overwrite_fake_agent_crash(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        let task_id = manager.start_turn(&thread.id, "崩溃测试", &[]).unwrap();
        let turn = wait_turn(&manager, &task_id, 30).await;

        let (events, _) = turn.snapshot_from(0);
        assert!(events.iter().any(|event| event["type"] == "error"), "应有错误事件");
        // 回归：异常收束也必须把已流式吐出的内容落库（否则前端「输出一停就消失」）
        let messages = manager.store.thread_messages(&thread.id, 100).unwrap();
        let assistant: Vec<_> = messages.iter().filter(|m| m.role == "assistant").collect();
        assert_eq!(assistant.len(), 1, "崩溃回合的内容应恰好落一条助手消息");
        assert!(assistant[0].text.contains("崩溃前已流式输出的回复"));
        assert!(assistant[0].thinking.contains("崩溃前思考"));
        assert!(!assistant[0].blocks.is_empty());
    }

    /// 「流式吐内容后挂起不响应」的 agent：回合悬在 prompt 等待中（模拟长回合在飞）
    fn overwrite_fake_agent_hang(home: &Path) {
        let script = home.join("bin").join("kimi");
        std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, sys, time
def send(p): sys.stdout.write(json.dumps(p, ensure_ascii=False)+"\n"); sys.stdout.flush()
def loop():
    for line in sys.stdin:
        line=line.strip()
        if not line: continue
        msg=json.loads(line); rid=msg.get("id"); m=msg.get("method")
        if m=="initialize": send({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":1}})
        elif m=="session/new": send({"jsonrpc":"2.0","id":rid,"result":{"sessionId":"fake-acp-hang-001"}})
        elif m=="session/prompt":
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"挂起前已输出的进度"}}}})
            time.sleep(600)  # 不响应 prompt，模拟长回合在飞
        elif m=="ping": send({"jsonrpc":"2.0","id":rid,"result":{}})
loop()
"#,
        )
        .unwrap();
    }

    #[tokio::test]
    async fn switch_agent_mid_turn_persists_streamed_content() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        overwrite_fake_agent_hang(home.path());
        // codex 可执行占位（switch_agent 需要 resolve_executable 通过）
        let codex = home.path().join("bin").join("codex");
        std::fs::write(&codex, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let thread = create_kimi_thread(&manager, home.path());
        let task_id = manager.start_turn(&thread.id, "切换测试", &[]).unwrap();
        // 等内容已流式吐出（挂起回合在飞）
        for _ in 0..50 {
            let (events, _) = {
                let turns = manager.turns.lock().unwrap();
                let turn = turns.get(&task_id).cloned().expect("turn registered");
                drop(turns);
                turn.snapshot_from(0)
            };
            if events.iter().any(|event| event["type"] == "text") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // 在飞时切换 agent：回合应在「取消」路径收束且内容落库，不得拿旧 agent 重发
        manager.set_thread_agent(&thread.id, "codex").unwrap();
        wait_turn(&manager, &task_id, 30).await;

        let messages = manager.store.thread_messages(&thread.id, 100).unwrap();
        let assistant: Vec<_> = messages.iter().filter(|m| m.role == "assistant").collect();
        assert_eq!(assistant.len(), 1, "挂起回合的内容应恰好落一条助手消息");
        assert!(assistant[0].text.contains("挂起前已输出的进度"));
        let updated = manager.get_thread(&thread.id).unwrap();
        assert_eq!(updated.source, "codex");
    }

    #[tokio::test]
    async fn checkpoint_reuses_single_row_per_turn() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        overwrite_fake_agent_hang(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        let task_id = manager.start_turn(&thread.id, "checkpoint 测试", &[]).unwrap();
        let mut turn = None;
        for _ in 0..50 {
            {
                let turns = manager.turns.lock().unwrap();
                if let Some(handle) = turns.get(&task_id) {
                    let (events, _) = handle.snapshot_from(0);
                    if events.iter().any(|event| event["type"] == "text") {
                        turn = Some(handle.clone());
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let turn = turn.expect("text event should arrive");

        // 模拟两次 checkpoint tick：必须复用同一行，不得每次插入新行
        turn.checkpoint_tick(&manager.store, &thread.id);
        turn.checkpoint_tick(&manager.store, &thread.id);
        let rows = manager
            .store
            .thread_messages(&thread.id, 100)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "assistant")
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 1, "checkpoint 必须原地更新同一行");
        let checkpoint_id = rows[0].id;
        assert!(rows[0].text.contains("挂起前已输出的进度"));

        // 回合收束（换 agent 触发取消路径）：终写复用同一行
        let codex = home.path().join("bin").join("codex");
        std::fs::write(&codex, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        manager.set_thread_agent(&thread.id, "codex").unwrap();
        wait_turn(&manager, &task_id, 30).await;

        let rows = manager
            .store
            .thread_messages(&thread.id, 100)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "assistant")
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 1, "终写不得另起新行");
        assert_eq!(rows[0].id, checkpoint_id, "终写应复用 checkpoint 行");
        assert!(rows[0].text.contains("挂起前已输出的进度"));
    }

    /// 覆写 fake agent：回复中回显是否收到 thread-history.md 附件
    /// （session/load 假装成功但给空会话——模拟 minimax 的静默恢复失败形态）
    fn overwrite_fake_agent_echo_hist(home: &Path) {
        let script = home.join("bin").join("kimi");
        std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import json, sys, threading
def send(p): sys.stdout.write(json.dumps(p, ensure_ascii=False)+"\n"); sys.stdout.flush()
def loop():
    for line in sys.stdin:
        line=line.strip()
        if not line: continue
        msg=json.loads(line); rid=msg.get("id"); m=msg.get("method")
        if m=="initialize": send({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":1}})
        elif m=="session/load": send({"jsonrpc":"2.0","id":rid,"result":{"sessionId":msg["params"]["sessionId"]}})  # 报成功但不恢复
        elif m=="session/new": send({"jsonrpc":"2.0","id":rid,"result":{"sessionId":"fake-acp-echo-001"}})
        elif m=="session/prompt":
            raw=json.dumps(msg.get("params",{}).get("prompt",[]), ensure_ascii=False)
            hist = "thread-history.md" in raw
            send({"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":("HIST=yes" if hist else "HIST=no")}}}})
            send({"jsonrpc":"2.0","id":rid,"result":{"stopReason":"end_turn"}})
        elif m=="ping": send({"jsonrpc":"2.0","id":rid,"result":{}})
t=threading.Thread(target=loop,daemon=True); t.start(); t.join()
"#,
        )
        .unwrap();
    }

    /// 线上回归：应用重启后线程带着 acp_session_id，agent 的 session/load 报成功
    /// 却给空会话（无上下文）——新客户端首回合必须注入 thread-history 兜底
    #[tokio::test]
    async fn fresh_client_first_turn_injects_history_even_if_load_claims_success() {
        let _guard = E2E_MUTEX.lock().unwrap();
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let manager = make_manager(home.path(), data.path());
        overwrite_fake_agent_echo_hist(home.path());

        let thread = create_kimi_thread(&manager, home.path());
        // 伪造「重启前的会话引用」+ 已有历史（上一回合的助手消息）
        manager
            .store
            .set_thread_acp_session(&thread.id, Some("mvs_prior_session"))
            .unwrap();
        manager
            .store
            .append_chat_message(&thread.id, "assistant", "上一回合的结论", &crate::store::utc_now(), None, "", None)
            .unwrap();

        // 首回合：新客户端 + load 报成功 → 仍必须注入历史
        let task_id = manager.start_turn(&thread.id, "继续", &[]).unwrap();
        wait_turn(&manager, &task_id, 30).await;
        let messages = manager.store.thread_messages(&thread.id, 100).unwrap();
        let first = messages
            .iter()
            .filter(|m| m.role == "assistant")
            .last()
            .expect("first turn assistant message");
        assert!(first.text.contains("HIST=yes"), "新客户端首回合应注入 thread-history：{}", first.text);

        // 第二回合：同一客户端已完成过回合（有真上下文）→ 不再注入
        let task_id = manager.start_turn(&thread.id, "再问一句", &[]).unwrap();
        wait_turn(&manager, &task_id, 30).await;
        let messages = manager.store.thread_messages(&thread.id, 100).unwrap();
        let second = messages
            .iter()
            .filter(|m| m.role == "assistant")
            .last()
            .expect("second turn assistant message");
        assert!(second.text.contains("HIST=no"), "已建立上下文的客户端不应重复注入：{}", second.text);
    }
}

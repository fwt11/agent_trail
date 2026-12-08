//! acp.py 的 Rust 对应物：ACP（Agent Client Protocol）客户端。
//!
//! JSON-RPC 2.0 over stdio（ndjson）。一个 AcpClient = 一个 agent 子进程
//! + 一个会话。方言要点（kimi 2.8.1 真机实测）：
//! - initialize → session/new → {sessionId, configOptions}
//! - session/prompt 阻塞至 stopReason；更新经通知推送
//! - session/request_permission（需回复 outcome）→ 交互审批
//!
//! Rust 结构：读循环在独立 tokio task；请求-响应用 oneshot 配对；
//! 更新/权限/关闭经 mpsc 通道交 ChatManager 分发；权限决策经
//! `reply_permission` 回写 stdin（绝不能阻塞读循环）。

use std::collections::HashMap;

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::sync::oneshot;

pub const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(20);
pub const SESSION_TIMEOUT: Duration = Duration::from_secs(30);
pub const PROTOCOL_VERSION: i64 = 1;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct AcpError(pub String);

/// 读循环分发的事件：更新载荷 / 权限请求（需回复 outcome）/ 进程关闭。
#[derive(Debug)]
pub enum AcpEvent {
    #[allow(dead_code)] // session/update 走同步回调时的备用通道
    Update(Value),
    Permission { request_id: i64, params: Value },
    Closed,
}

pub struct AcpClient(Arc<Inner>);

pub type UpdateCallback = Arc<dyn Fn(&str, &Value) + Send + Sync>;

struct Inner {
    child: Mutex<Option<Child>>,
    stdin: tokio::sync::Mutex<Option<tokio::process::ChildStdin>>,
    closed: AtomicBool,
    pending: Mutex<HashMap<i64, oneshot::Sender<Value>>>,
    next_id: AtomicI64,
    events: mpsc::UnboundedSender<AcpEvent>,
    /// 读循环内联调用的同步更新回调（保证更新先于响应处理）
    on_update: Mutex<Option<UpdateCallback>>,
    session_id: Mutex<Option<String>>,
    resumed_fallback: AtomicBool,
    /// 本客户端进程是否成功完成过至少一次 prompt（新客户端首回合按恢复注入处理）
    completed_turn: AtomicBool,
    config_options: Mutex<Vec<Value>>,
    modes: Mutex<Option<Value>>,
    permission_reply: mpsc::UnboundedSender<(i64, Value)>,
    cwd: String,
    /// 会话活动计数：每收到 session/update / 审批请求 +1（prompt 看门狗的「进展」信号）
    update_tick: AtomicU64,
    /// 内容活动计数：只有 session/update +1（审批/心跳等控制活动不算）。
    /// 停滞巡检用——agent 把更新攒着不发的窗口（2026-12-08 codebuddy 断流 7 分钟）
    /// 在 update_tick 里被审批请求掩盖，这里才是真实的内容进展。
    content_tick: AtomicU64,
    /// bind_client 绑定线程后设置的 thread_id（读循环同步回调使用）
    on_update_label: Mutex<String>,
}

impl Clone for AcpClient {
    fn clone(&self) -> Self {
        AcpClient(self.0.clone())
    }
}

impl AcpClient {
    /// 启动子进程 + initialize 握手。事件经 `events` 通道交给调用方；
    /// 权限决策经 `reply_permission` 回写。
    pub async fn start(
        command: &[String],
        cwd: &str,
        env: &HashMap<String, String>,
    ) -> Result<(AcpClient, mpsc::UnboundedReceiver<AcpEvent>), AcpError> {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (reply_tx, mut reply_rx) = mpsc::unbounded_channel::<(i64, Value)>();

        let mut spawn = Command::new(&command[0]);
        spawn
            .args(&command[1..])
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .env_clear()
            .envs(env);
        #[cfg(unix)]
        spawn.process_group(0); // 独立进程组：tokio Command 自带方法
        let mut child = spawn
            .spawn()
            .map_err(|error| AcpError(format!("failed to start agent: {error}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AcpError("agent stdin unavailable".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AcpError("agent stdout unavailable".to_string()))?;

        let client = AcpClient(Arc::new(Inner {
            child: Mutex::new(Some(child)),
            stdin: tokio::sync::Mutex::new(Some(stdin)),
            closed: AtomicBool::new(false),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicI64::new(1),
            events: event_tx,
            session_id: Mutex::new(None),
            resumed_fallback: AtomicBool::new(false),
            completed_turn: AtomicBool::new(false),
            config_options: Mutex::new(Vec::new()),
            modes: Mutex::new(None),
            on_update: Mutex::new(None),
            on_update_label: Mutex::new(String::new()),
            update_tick: AtomicU64::new(0),
            content_tick: AtomicU64::new(0),
            permission_reply: reply_tx,
            cwd: cwd.to_string(),
        }));

        // 读循环：响应配对 + 通知分发 + server 请求处理
        let reader_inner = client.0.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => {
                        #[cfg(test)]
                        eprintln!("[dbg acp] reader EOF");
                        break;
                    }
                    Ok(_) => {}
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(message) = serde_json::from_str::<Value>(trimmed) else {
                    #[cfg(test)]
                    eprintln!("[dbg acp] read non-json: {}", &trimmed[..trimmed.len().min(60)]);
                    continue;
                };
                if !message.is_object() {
                    continue;
                }
                #[cfg(test)]
                eprintln!("[dbg acp] read: method={:?} id={:?}", 
                    message.get("method").and_then(Value::as_str),
                    message.get("id").map(|v| v.to_string()));
                dispatch(&reader_inner, message);
            }
            reader_inner.closed.store(true, Ordering::SeqCst);
            {
                let mut pending = reader_inner.pending.lock().unwrap();
                for (_id, sender) in pending.drain() {
                    let _ = sender.send(Value::Null);
                }
            }
            let _ = reader_inner.events.send(AcpEvent::Closed);
        });

        // 权限决策回写泵：reply 通道 → 写入 stdin
        {
            let pump_inner = client.0.clone();
            tokio::spawn(async move {
                while let Some((request_id, outcome)) = reply_rx.recv().await {
                    let payload = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": request_id,
                        "result": outcome,
                    });
                    let _ = send_payload(&pump_inner, &payload).await;
                }
            });
        }

        // initialize 握手
        #[cfg(test)]
        eprintln!("[dbg acp] sending initialize");
        let response = client
            .request(
                "initialize",
                &serde_json::json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "clientCapabilities": {
                        "fs": {"readTextFile": false, "writeTextFile": false}
                    },
                }),
                Some(INITIALIZE_TIMEOUT),
            )
            .await?;
        if response.get("error").is_some_and(|error| !error.is_null()) {
            client.close().await;
            let detail = response
                .get("error")
                .map(|error| error.to_string())
                .unwrap_or_default();
            return Err(AcpError(format!(
                "agent initialize failed: {}",
                detail.chars().take(200).collect::<String>()
            )));
        }
        #[cfg(test)]
        eprintln!("[dbg acp] initialize ok, response null={}", response.is_null());

        Ok((client, event_rx))
    }

    /// 发送请求并等待响应。超时/EOF 返回 `Value::Null`（上层按超时处理）。
    pub async fn request(
        &self,
        method: &str,
        params: &Value,
        timeout: Option<Duration>,
    ) -> Result<Value, AcpError> {
        if self.0.closed.load(Ordering::SeqCst) {
            return Err(AcpError("agent pipe closed".to_string()));
        }
        let request_id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        self.0.pending.lock().unwrap().insert(request_id, sender);
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "method": method,
            "params": params,
        });
        if let Err(error) = send_payload(&self.0, &payload).await {
            self.0.pending.lock().unwrap().remove(&request_id);
            return Err(AcpError(format!("agent pipe closed: {error}")));
        }
        let response = match timeout {
            Some(duration) => match tokio::time::timeout(duration, receiver).await {
                Ok(Ok(result)) => result,
                Ok(Err(_)) | Err(_) => {
                    self.0.pending.lock().unwrap().remove(&request_id);
                    return Ok(Value::Null);
                }
            },
            None => receiver.await.unwrap_or(Value::Null),
        };
        Ok(response)
    }

    /// session/new → adopt_session
    pub async fn new_session(&self, cwd: &str) -> Result<Value, AcpError> {
        let response = self
            .request(
                "session/new",
                &serde_json::json!({"cwd": cwd, "mcpServers": []}),
                Some(SESSION_TIMEOUT),
            )
            .await?;
        self.adopt_session(response, "session/new", None).await
    }

    /// session/load → adopt_session（sessionId 以入参兜底——不少 agent
    /// 响应体不再重复 sessionId，漏兜底会误触发 session/new 丢上下文）
    pub async fn load_session(&self, acp_session_id: &str, cwd: &str) -> Result<Value, AcpError> {
        let response = self
            .request(
                "session/load",
                &serde_json::json!({
                    "sessionId": acp_session_id,
                    "cwd": cwd,
                    "mcpServers": [],
                }),
                Some(SESSION_TIMEOUT),
            )
            .await?;
        self.adopt_session(response, "session/load", Some(acp_session_id))
            .await
    }

    async fn adopt_session(
        &self,
        response: Value,
        label: &str,
        fallback_session_id: Option<&str>,
    ) -> Result<Value, AcpError> {
        #[cfg(test)]
        eprintln!("[dbg acp] {label} response null={}", response.is_null());
        if response.is_null() {
            return Err(AcpError(format!("{label} timed out")));
        }
        if let Some(error) = response.get("error").filter(|error| !error.is_null()) {
            let detail = error.to_string();
            return Err(AcpError(format!(
                "{label} failed: {}",
                detail.chars().take(200).collect::<String>()
            )));
        }
        let result = response.get("result").cloned().unwrap_or(Value::Null);
        let result = if result.is_null() { &Value::Object(Default::default()) } else { &result };
        let session_id = result
            .get("sessionId")
            .and_then(Value::as_str)
            .map(String::from);
        {
            let mut current = self.0.session_id.lock().unwrap();
            *current = session_id
                .or_else(|| fallback_session_id.map(String::from))
                .or_else(|| current.clone());
        }
        let config_options = result
            .get("configOptions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        *self.0.config_options.lock().unwrap() = config_options.clone();
        let modes = result.get("modes").cloned();
        // 旧版规范：agent 用 modes 表达权限模式而没有 configOptions——
        // 合成同形的 mode 选项，前端与设置逻辑无需分辨方言。
        if modes.is_some()
            && !config_options
                .iter()
                .any(|option| option.get("id").and_then(Value::as_str) == Some("mode"))
        {
            if let Some(modes) = &modes {
                let available: Vec<Value> = modes
                    .get("availableModes")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|mode| {
                                let id = mode.get("id").and_then(Value::as_str)?;
                                if id.is_empty() {
                                    return None;
                                }
                                Some(serde_json::json!({
                                    "value": id,
                                    "name": mode.get("name").and_then(Value::as_str).unwrap_or(id),
                                }))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if !available.is_empty() {
                    let mut options = self.0.config_options.lock().unwrap();
                    options.push(serde_json::json!({
                        "id": "mode",
                        "name": "Mode",
                        "category": "mode",
                        "currentValue": modes.get("currentModeId"),
                        "options": available,
                    }));
                }
            }
        }
        *self.0.modes.lock().unwrap() = modes;
        Ok(result.clone())
    }

    /// set_config：兼容三种方言（set_config_option → set_mode → set_model）
    pub async fn set_config(&self, config_id: &str, value: &str) -> Result<(), AcpError> {
        let session_id = self
            .0
            .session_id
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| AcpError("session not established".to_string()))?;
        let has_option = self
            .0
            .config_options
            .lock()
            .unwrap()
            .iter()
            .any(|option| option.get("id").and_then(Value::as_str) == Some(config_id));
        if !has_option && config_id != "mode" && config_id != "model" {
            return Err(AcpError(format!("unsupported config: {config_id}")));
        }
        let mut last_error = String::from("timeout");
        if has_option {
            let response = self
                .request(
                    "session/set_config_option",
                    &serde_json::json!({
                        "sessionId": session_id,
                        "configId": config_id,
                        "value": value,
                    }),
                    Some(SESSION_TIMEOUT),
                )
                .await?;
            if response.get("error").is_none_or(Value::is_null) {
                let mut options = self.0.config_options.lock().unwrap();
                for option in options.iter_mut() {
                    if option.get("id").and_then(Value::as_str) == Some(config_id) {
                        option["currentValue"] = Value::from(value);
                    }
                }
                return Ok(());
            }
            last_error = response
                .get("error")
                .map(|error| error.to_string())
                .unwrap_or_default();
        }
        let has_modes = self.0.modes.lock().unwrap().is_some();
        if config_id == "mode" && has_modes {
            let response = self
                .request(
                    "session/set_mode",
                    &serde_json::json!({"sessionId": session_id, "modeId": value}),
                    Some(SESSION_TIMEOUT),
                )
                .await?;
            if response.get("error").is_none_or(Value::is_null) {
                if let Some(modes) = &mut *self.0.modes.lock().unwrap() {
                    modes["currentModeId"] = Value::from(value);
                }
                let mut options = self.0.config_options.lock().unwrap();
                for option in options.iter_mut() {
                    if option.get("id").and_then(Value::as_str) == Some("mode") {
                        option["currentValue"] = Value::from(value);
                    }
                }
                return Ok(());
            }
            last_error = response
                .get("error")
                .map(|error| error.to_string())
                .unwrap_or_default();
        }
        if config_id == "model" {
            let response = self
                .request(
                    "session/set_model",
                    &serde_json::json!({"sessionId": session_id, "modelId": value}),
                    Some(SESSION_TIMEOUT),
                )
                .await?;
            if response.get("error").is_none_or(Value::is_null) {
                let mut options = self.0.config_options.lock().unwrap();
                for option in options.iter_mut() {
                    if option.get("id").and_then(Value::as_str) == Some("model") {
                        option["currentValue"] = Value::from(value);
                    }
                }
                return Ok(());
            }
            last_error = response
                .get("error")
                .map(|error| error.to_string())
                .unwrap_or_default();
        }
        Err(AcpError(format!(
            "set {config_id} failed: {}",
            last_error.chars().take(200).collect::<String>()
        )))
    }

    pub fn current_config(&self, config_id: &str) -> Option<String> {
        self.0
            .config_options
            .lock()
            .unwrap()
            .iter()
            .find(|option| option.get("id").and_then(Value::as_str) == Some(config_id))
            .and_then(|option| {
                option
                    .get("currentValue")
                    .and_then(Value::as_str)
                    .map(String::from)
            })
    }

    pub fn config_options(&self) -> Vec<Value> {
        self.0.config_options.lock().unwrap().clone()
    }

    pub fn session_id(&self) -> Option<String> {
        self.0.session_id.lock().unwrap().clone()
    }

    /// 内容活动计数（只含 session/update）：manager 停滞巡检读取
    pub fn content_tick(&self) -> u64 {
        self.0.content_tick.load(Ordering::SeqCst)
    }

    pub fn cwd(&self) -> &str {
        &self.0.cwd
    }

    /// session/prompt：发送一轮多模态输入，阻塞到回合结束返回 stopReason。
    pub async fn prompt_blocks(&self, blocks: &[Value]) -> Result<String, AcpError> {
        #[cfg(test)]
        eprintln!("[dbg acp] sending prompt");
        let session_id = self
            .0
            .session_id
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| AcpError("session not established".to_string()))?;
        // 进度看门狗：session/update / 审批请求都算「有进展」并续期等待；
        // 连续 IDLE_LIMIT 无任何通知才算真挂起（发 session/cancel 后报错）。
        // 静态超时会误杀长任务——实测 MiniMax 跑测试 309s 被旧值 300s 掐掉，
        // 而它实际还挂着 pending 工具调用。
        const IDLE_LIMIT: Duration = Duration::from_secs(300);
        const TOTAL_LIMIT: Duration = Duration::from_secs(4 * 3600);
        let request_id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, mut receiver) = oneshot::channel();
        self.0.pending.lock().unwrap().insert(request_id, sender);
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "method": "session/prompt",
            "params": {"sessionId": session_id, "prompt": blocks},
        });
        if let Err(error) = send_payload(&self.0, &payload).await {
            self.0.pending.lock().unwrap().remove(&request_id);
            return Err(AcpError(format!("agent pipe closed: {error}")));
        }
        let mut last_tick = self.0.update_tick.load(Ordering::SeqCst);
        let started = std::time::Instant::now();
        let response = loop {
            match tokio::time::timeout(IDLE_LIMIT, &mut receiver).await {
                Ok(Ok(result)) => break result,
                Ok(Err(_)) => break Value::Null, // pending 被移除（进程关闭清场）
                Err(_elapsed) => {
                    let now = self.0.update_tick.load(Ordering::SeqCst);
                    if now != last_tick {
                        last_tick = now; // 有进展：续期，pending 保持在册
                        continue;
                    }
                    if started.elapsed() >= TOTAL_LIMIT {
                        self.0.pending.lock().unwrap().remove(&request_id);
                        self.cancel().await;
                        return Err(AcpError(
                            "prompt exceeded absolute limit (4h) — cancelled".to_string(),
                        ));
                    }
                    // 真挂起：IDLE 内无任何活动 → 取消回合并报错（内容有 checkpoint 不丢）
                    crate::logging::warn(&format!(
                        "chat prompt watchdog cancel: session={session_id} \
                         idle={}s total={}s content_tick={}",
                        IDLE_LIMIT.as_secs(),
                        started.elapsed().as_secs(),
                        self.content_tick()
                    ));
                    self.0.pending.lock().unwrap().remove(&request_id);
                    self.cancel().await;
                    return Err(AcpError(
                        "prompt stalled: no agent progress for 300s (cancelled)".to_string(),
                    ));
                }
            }
        };
        #[cfg(test)]
        eprintln!("[dbg acp] prompt response null={}", response.is_null());
        if response.is_null() {
            return Err(AcpError("prompt timed out".to_string()));
        }
        if let Some(error) = response.get("error").filter(|error| !error.is_null()) {
            let detail = error.to_string();
            return Err(AcpError(format!(
                "prompt failed: {}",
                detail.chars().take(200).collect::<String>()
            )));
        }
        self.0.completed_turn.store(true, Ordering::SeqCst);
        Ok(response
            .get("result")
            .and_then(|result| result.get("stopReason"))
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| "end_turn".to_string()))
    }

    #[allow(dead_code)] // 便捷构造，后续 image 块复用
    pub fn text_prompt_blocks(text: &str) -> Vec<Value> {
        vec![serde_json::json!({"type": "text", "text": text})]
    }

    /// session/cancel 通知
    pub async fn cancel(&self) {
        let session_id = self.0.session_id.lock().unwrap().clone();
        let Some(session_id) = session_id else {
            return;
        };
        if !self.alive() {
            return;
        }
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": {"sessionId": session_id},
        });
        let _ = send_payload(&self.0, &payload).await;
    }

    /// 权限决策回写（approval 通道决策完成后调用）
    pub async fn reply_permission(&self, request_id: i64, outcome: Value) {
        let _ = self.0.permission_reply.send((request_id, outcome));
    }

    pub fn alive(&self) -> bool {
        if self.0.closed.load(Ordering::SeqCst) {
            return false;
        }
        match self.0.child.try_lock() {
            Ok(mut guard) => {
                if let Some(child) = guard.as_mut() {
                    matches!(child.try_wait(), Ok(None))
                } else {
                    false
                }
            }
            Err(_) => true, // close() 正在等它退出：视为存活
        }
    }

    /// 关闭：stdin 关闭 → 等 5s → killpg SIGKILL
    pub async fn close(&self) {
        if self.0.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(mut stdin) = self.0.stdin.lock().await.take() {
            let _ = stdin.shutdown().await;
        }
        let child = self.0.child.lock().unwrap().take();
        if let Some(mut child) = child {
            match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
                Ok(_) => {}
                // 超时：杀整组（agent 会派生工具子进程，只杀主进程不够）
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
                }
            }
        }
        self.wake_pending();
    }

    fn wake_pending(&self) {
        let mut pending = self.0.pending.lock().unwrap();
        for (_id, sender) in pending.drain() {
            let _ = sender.send(Value::Null);
        }
    }

    /// 设置读循环内联的同步更新回调（bind_client 调用）
    pub fn set_update_callback(&self, callback: UpdateCallback, label: &str) {
        *self.0.on_update.lock().unwrap() = Some(callback);
        *self.0.on_update_label.lock().unwrap() = label.to_string();
    }

    pub fn set_resumed_fallback(&self, value: bool) {
        self.0.resumed_fallback.store(value, Ordering::SeqCst);
    }

    #[allow(dead_code)]
    pub fn take_resumed_fallback(&self) -> bool {
        self.0.resumed_fallback.swap(false, Ordering::SeqCst)
    }

    pub fn resumed_fallback(&self) -> bool {
        self.0.resumed_fallback.load(Ordering::SeqCst)
    }

    /// 新客户端（进程刚起、尚未成功完成过任何 prompt）的恢复注入依据：
    /// session/load 报成功不代表真的恢复了上下文（如 minimax 返回 ok 但给空会话），
    /// 首回合宁可冗余注入 thread-history 也不能让 agent 裸奔。
    pub fn has_completed_turn(&self) -> bool {
        self.0.completed_turn.load(Ordering::SeqCst)
    }
}

async fn send_payload(inner: &Inner, payload: &Value) -> Result<(), std::io::Error> {
    #[cfg(test)]
    if let Some(method) = payload.get("method") {
        eprintln!("[dbg acp] sending: {}", method.as_str().unwrap_or("?"));
    }
    let mut stdin_guard = inner.stdin.lock().await;
    let Some(stdin) = stdin_guard.as_mut() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotConnected,
            "agent not running",
        ));
    };
    let line = format!("{}\n", serde_json::to_string(payload).unwrap_or_default());
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await?;
    Ok(())
}

/// 读循环分发：响应配对 / 权限请求 / ping / 其他请求 -32601 / 更新通知
fn dispatch(inner: &Arc<Inner>, message: Value) {
    let request_id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).map(String::from);

    if let Some(id_value) = &request_id {
        if method.is_none() && (message.get("result").is_some() || message.get("error").is_some()) {
            let id = id_value.as_i64().unwrap_or(-1);
            let sender = inner.pending.lock().unwrap().remove(&id);
            if let Some(sender) = sender {
                let _ = sender.send(message.clone());
            }
            return;
        }
    }

    match method.as_deref() {
        Some("session/request_permission") => {
            inner.update_tick.fetch_add(1, Ordering::SeqCst); // 等审批也是活动（审批有自身超时）
            // 审批需阻塞等待用户点击（最多 300s）：交由上层任务处理，
            // 绝不能阻塞读循环，否则审批期间 ping/update/cancel 全部卡死。
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            let request_id = request_id.and_then(|value| value.as_i64()).unwrap_or(-1);
            let _ = inner.events.send(AcpEvent::Permission { request_id, params });
        }
        Some("ping") => {
            if let Some(id_value) = &request_id {
                let payload = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id_value,
                    "result": {},
                });
                let inner = inner.clone();
                tokio::spawn(async move {
                    let _ = send_payload(&inner, &payload).await;
                });
            }
        }
        // 通知（method 有值但无 id）：session/update → 同步回调处理。
        // 这里是读循环的关键路径：更新必须先于响应处理（对齐 Python
        // 读线程内联调用 on_update 的行为），否则竞态丢失流式事件。
        Some("session/update") | Some("session/development/update") => {
            inner.update_tick.fetch_add(1, Ordering::SeqCst);
            inner.content_tick.fetch_add(1, Ordering::SeqCst);
            if let Some(update) = message
                .get("params")
                .and_then(|params| params.get("update"))
                .cloned()
            {
                let callback = inner.on_update.lock().unwrap().clone();
                if let Some(callback) = callback {
                    let label = inner.on_update_label.lock().unwrap().clone();
                    callback(&label, &update);
                }
            }
        }
        Some(method) if request_id.is_some() => {
            // 其余 agent→client 请求（带 id 需要响应）：明确拒绝而不是让对端干等
            if let Some(id_value) = &request_id {
                let payload = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id_value,
                    "error": {"code": -32601, "message": format!("method not supported: {method}")},
                });
                let inner = inner.clone();
                tokio::spawn(async move {
                    let _ = send_payload(&inner, &payload).await;
                });
            }
        }
        _ => {
            // 其他通知：忽略
        }
    }
}

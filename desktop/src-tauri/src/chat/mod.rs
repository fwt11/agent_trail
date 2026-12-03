//! chat.py / acp.py / chat_parsers.py 的 Rust 对应物（M2）。
//!
//! - `acp`：ACP 协议客户端（JSON-RPC over stdio）
//! - `parsers`：one-shot 后端注册表（argv 模板 + stdout 行解析）
//! - `manager`：ChatManager（回合状态机 / SSE 重放 / 审批 / 限流 / 回收）
pub mod acp;
pub mod manager;
pub mod parsers;

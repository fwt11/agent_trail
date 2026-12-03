//! adapters/base.py + adapters/__init__.py 的 Rust 对应物。
//!
//! 注册顺序与 Python 版一致（kimi-code → … → claude-code），source 名是
//! 前端图标/筛选的匹配键，不可改名。

pub mod claude_code;
pub mod codebuddy;
pub mod codex;
pub mod deepseek_harness;
pub mod jsonl_utils;
pub mod kimi_code;
pub mod minimax_code;
pub mod opencode;
pub mod pi;
#[allow(clippy::module_inception)]
pub mod sqlite_utils;
pub mod zcode;

use std::path::{Path, PathBuf};

use crate::models::{ActivitySession, AdapterStatus, ConversationContent, ResumePlan};

pub trait Adapter: Send + Sync {
    /// models.AdapterStatus.kind 同名值
    fn source(&self) -> &'static str;

    fn adapter_version(&self) -> i64 {
        1
    }

    fn discover(&self) -> AdapterStatus;

    /// (path, recursive)：watcher 订阅的目录
    fn watch_roots(&self) -> Vec<(PathBuf, bool)> {
        Vec::new()
    }

    /// 指纹未变时返回 changed=false 且 sessions 为空（跳过写库）。
    /// Err 对齐 Python 版「适配器抛异常 → kind=error 状态」的语义。
    fn scan(&self, previous_fingerprint: Option<&str>, now: &str) -> Result<ScanResult, String>;

    fn resume_plan(&self, session: &ActivitySession) -> ResumePlan;

    /// 正文惰性解析；不支持的适配器返回 None。解析必须防御式：
    /// 单条失败跳过而不是整体失败。
    fn read_messages(&self, _session: &ActivitySession) -> Option<ConversationContent> {
        None
    }

    /// 是否实现正文读取（对齐 Python 版 `read_messages is not BaseAdapter.read_messages`）
    fn supports_content(&self) -> bool {
        false
    }
}

pub struct ScanResult {
    pub status: AdapterStatus,
    pub fingerprint: Option<String>,
    pub sessions: Vec<ActivitySession>,
    pub changed: bool,
}

impl ScanResult {
    pub fn unchanged(status: AdapterStatus, fingerprint: Option<String>) -> Self {
        ScanResult {
            status,
            fingerprint,
            sessions: Vec::new(),
            changed: false,
        }
    }
}

/// adapters.default_adapters：注册顺序与 Python 版一致。
pub fn default_adapters(home: &Path) -> Vec<std::sync::Arc<dyn Adapter>> {
    vec![
        // 注册顺序与 adapters/__init__.py 一致
        std::sync::Arc::new(kimi_code::KimiCodeAdapter::new(home)),
        std::sync::Arc::new(codebuddy::CodeBuddyAdapter::new(home)),
        std::sync::Arc::new(pi::PiAdapter::new(home)),
        std::sync::Arc::new(deepseek_harness::DeepSeekHarnessAdapter::new(home)),
        std::sync::Arc::new(minimax_code::MiniMaxCodeAdapter::new(home)),
        std::sync::Arc::new(zcode::ZCodeAdapter::new(home)),
        std::sync::Arc::new(opencode::OpenCodeAdapter::new(home)),
        std::sync::Arc::new(codex::CodexAdapter::new(home)),
        std::sync::Arc::new(claude_code::ClaudeCodeAdapter::new(home)),
    ]
}

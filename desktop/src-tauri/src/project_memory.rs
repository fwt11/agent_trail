//! project_memory.py 的 Rust 对应物：项目记忆三件套 + AGENTS.md 桥接段。
//!
//! 写入纪律：只在交接时初始化（源素材填充）与追加 TASKS 增量；
//! 不做回合结束的 record turn（第二版再上）。
//! 目录约定：新建统一使用 `.session-trail/`；若已有 `session-trail/` 则沿用。

use std::path::{Path, PathBuf};

use serde_json::Value;

pub const MEMORY_DIR: &str = ".session-trail";
pub const LEGACY_MEMORY_DIR: &str = "session-trail";
pub const PROJECT_FILE: &str = "PROJECT.md";
#[allow(dead_code)] // bridge_block 引用路径字符串直接生成
pub const DECISIONS_FILE: &str = "DECISIONS.md";
pub const TASKS_FILE: &str = "TASKS.md";

pub const BRIDGE_BEGIN: &str = "<!-- session-trail:project-memory begin -->";
pub const BRIDGE_END: &str = "<!-- session-trail:project-memory end -->";
pub const NATIVE_MEMORY_FILES: &[&str] = &["AGENTS.md", "CLAUDE.md", "KIMI.md"];

/// resolve_memory_dir：优先 `.session-trail/`，不存在时兼容旧 `session-trail/`
pub fn resolve_memory_dir(workdir: &Path) -> PathBuf {
    let primary = workdir.join(MEMORY_DIR);
    if primary.is_dir() {
        return primary;
    }
    let legacy = workdir.join(LEGACY_MEMORY_DIR);
    if legacy.is_dir() {
        return legacy;
    }
    primary
}

fn fmt_now() -> String {
    chrono::Utc::now().format("%Y-%m-%d %H:%M UTC").to_string()
}

/// 交接驱动的三件套初始化：不存在才创建（绝不覆盖用户已有记忆）。
/// 返回新建文件路径列表。
pub fn initialize_memory(workdir: &Path, source_label: &str, brief: &str) -> Vec<PathBuf> {
    let base = resolve_memory_dir(workdir);
    let _ = std::fs::create_dir_all(&base);
    let mut created: Vec<PathBuf> = Vec::new();
    let _ = brief; // 源简报占位：第二版 record turn 时填充

    let project_path = base.join(PROJECT_FILE);
    if !project_path.exists() {
        let content = format!(
            "# 项目状态\n\n\
             - 初始化：{}（由 {} 的交接创建）\n\
             - 来源会话简报见交接线程附件\n\n\
             ## 当前状态\n\n（由接管 agent 在了解现状后更新）\n\n\
             ## 下一步\n\n（待补充）\n",
            fmt_now(),
            source_label
        );
        if std::fs::write(&project_path, content).is_ok() {
            created.push(project_path);
        }
    }

    let decisions_path = base.join("DECISIONS.md");
    if !decisions_path.exists() {
        let content = format!(
            "# 项目决定\n\n\
             <!-- append-only：新决定追加在末尾，旧决定不删除 -->\n\n\
             - {} 项目记忆初始化（来源：{} 交接）\n",
            fmt_now(),
            source_label
        );
        if std::fs::write(&decisions_path, content).is_ok() {
            created.push(decisions_path);
        }
    }

    let tasks_path = base.join(TASKS_FILE);
    if !tasks_path.exists() {
        let content = format!(
            "# 待办\n\n\
             <!-- 语法：- [ ] 待办 / - [x] 已完成 / - [!] 受阻: 原因 -->\n\n\
             - [ ] 阅读交接简报与全量记录，确认任务现状\n"
        );
        if std::fs::write(&tasks_path, content).is_ok() {
            created.push(tasks_path);
        }
    }
    created
}

fn bridge_block(dir_name: &str) -> String {
    format!(
        "{}\n\
         ## 项目记忆（session-trail 维护）\n\n\
         以下文件是本项目的权威记忆，任务开始时请先阅读，状态变化时同步更新：\n\n\
         - 项目状态：`{}/PROJECT.md`\n\
         - 已有决定：`{}/DECISIONS.md`\n\
         - 任务清单：`{}/TASKS.md`\n\
         {}\n",
        BRIDGE_BEGIN,
        dir_name,
        dir_name,
        dir_name,
        BRIDGE_END
    )
}

/// sync_native_memory：把三件套引用段注入/更新各 agent 原生记忆文件。
/// 返回 {file: action}。
pub fn sync_native_memory(workdir: &Path) -> serde_json::Map<String, Value> {
    let mut actions = serde_json::Map::new();
    let base = match dirs::home_dir() {
        Some(_) => workdir.to_path_buf(),
        None => return actions,
    };
    if !base.is_dir() {
        return actions;
    }
    let block = bridge_block(&resolve_memory_dir(&base).to_string_lossy().rsplit('/').next().unwrap_or(MEMORY_DIR));
    for name in NATIVE_MEMORY_FILES {
        let path = base.join(name);
        let action = if !path.exists() {
            let content = format!("# {}\n\n{}\n", name, block);
            match std::fs::write(&path, content) {
                Ok(()) => "created".to_string(),
                Err(error) => format!("error: {error}"),
            }
        } else {
            match std::fs::read_to_string(&path) {
                Ok(mut content) => {
                    let begin = content.find(BRIDGE_BEGIN);
                    let end = content.find(BRIDGE_END);
                    let action = if let (Some(begin), Some(end)) = (begin, end) {
                        // 原位替换标记段
                        content =
                            format!("{}{}{}", &content[..begin], block, &content[end + BRIDGE_END.len()..]);
                        "updated"
                    } else {
                        content = format!("{}\n\n{}\n", content.trim_end_matches('\n'), block);
                        "appended"
                    };
                    if std::fs::write(&path, content).is_err() {
                        format!("error: write failed")
                    } else {
                        action.to_string()
                    }
                }
                Err(error) => format!("error: {error}"),
            }
        };
        actions.insert(name.to_string(), Value::from(action));
    }
    actions
}

/// append_task_notes：交接收束时把待办增量追加进 TASKS.md（存在才写）
pub fn append_task_notes(workdir: &Path, notes: &[String], source_label: &str) -> bool {
    if notes.is_empty() {
        return false;
    }
    let tasks_path = resolve_memory_dir(workdir).join(TASKS_FILE);
    if !tasks_path.is_file() {
        return false;
    }
    let lines: Vec<String> = notes
        .iter()
        .map(|note| format!("- [ ] {}（来自 {} 交接）", note, source_label))
        .collect();
    let Ok(existing) = std::fs::read_to_string(&tasks_path) else {
        return false;
    };
    let content = format!("{}\n{}\n", existing.trim_end_matches('\n'), lines.join("\n"));
    std::fs::write(&tasks_path, content).is_ok()
}

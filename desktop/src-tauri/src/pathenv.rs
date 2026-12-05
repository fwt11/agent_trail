//! pathenv.py 的 Rust 对应物：桌面启动的 PATH 补全。
//!
//! 从应用菜单/托盘启动时，进程 PATH 只有系统默认几项，找不到用户
//! 安装的 Agent CLI。这里把常见安装目录前置进进程 PATH（存在才加、
//! 去重、不改相对顺序、幂等）。

use std::path::PathBuf;

/// 各 Agent CLI 的常见安装目录（按 ~ 展开探测；Windows 同样适用）
pub const CANDIDATE_DIRS: &[&str] = &[
    "~/.kimi-code/bin",    // Kimi Code CLI
    "~/.local/bin",        // pipx / claude 原生安装器 / opencode 安装脚本
    "~/bin",
    "~/.opencode/bin",     // OpenCode
    "~/.codebuddy/bin",    // CodeBuddy
    "~/.claude/local",     // Claude Code（npm 本地形态）
    "~/.npm-global/bin",   // npm 自定义全局前缀
    "~/.minimax-code/bin", // MiniMax Code
    "~/.yarn/bin",
];

/// pathenv.augment_process_path：返回本次新增目录列表（幂等）。
/// `extra_dirs` 追加在标准候选目录之后（对齐 Python 的同名参数）。
pub fn augment_process_path(extra_dirs: &[&str]) -> Vec<String> {
    augment_process_path_with(
        extra_dirs,
        |key: &str| std::env::var_os(key),
        |path| std::env::set_var("PATH", path),
    )
}

fn augment_process_path_with(
    extra_dirs: &[&str],
    read: impl Fn(&str) -> Option<std::ffi::OsString>,
    write: impl Fn(&std::ffi::OsStr),
) -> Vec<String> {
    let current = read("PATH").unwrap_or_default();
    let separator: &str = if cfg!(windows) { ";" } else { ":" };
    let current_text = current.to_string_lossy().into_owned();
    let mut seen: Vec<String> = current_text
        .split(separator)
        .filter(|part| !part.is_empty())
        .map(normalize)
        .collect();
    let mut prepended: Vec<String> = Vec::new();
    let candidates: Vec<&str> = CANDIDATE_DIRS
        .iter()
        .copied()
        .chain(extra_dirs.iter().copied())
        .collect();
    for candidate in candidates {
        let expanded = expand_home(candidate);
        let Some(expanded) = expanded else { continue };
        let normalized = normalize(&expanded.to_string_lossy());
        if !expanded.is_dir() || seen.iter().any(|item| *item == normalized) {
            continue;
        }
        seen.insert(0, normalized.clone());
        prepended.push(normalized);
    }
    if !prepended.is_empty() {
        let mut parts: Vec<String> = prepended.clone();
        parts.extend(
            current_text
                .split(separator)
                .map(|part| part.to_string())
                .collect::<Vec<_>>(),
        );
        write(std::ffi::OsStr::new(&parts.join(separator)));
    }
    prepended
}

fn normalize(path: &str) -> String {
    // 轻量归一：折叠重复分隔符与尾斜杠（等价 normpath 的常见形态）
    let trimmed = path.trim_end_matches('/');
    let trimmed = if trimmed.is_empty() { "/" } else { trimmed };
    trimmed.split('/').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("/")
        .pipe(|joined| {
            if path.starts_with('/') {
                format!("/{joined}")
            } else if joined.is_empty() {
                ".".to_string()
            } else {
                joined
            }
        })
}

fn expand_home(candidate: &str) -> Option<PathBuf> {
    if candidate == "~" {
        return dirs::home_dir();
    }
    if let Some(rest) = candidate.strip_prefix("~/") {
        return dirs::home_dir().map(|home| home.join(rest));
    }
    Some(PathBuf::from(candidate))
}

trait Pipe: Sized {
    fn pipe<T>(self, function: impl FnOnce(Self) -> T) -> T {
        function(self)
    }
}
impl<T> Pipe for T {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::Mutex;

    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn prepends_existing_dirs_and_is_idempotent() {
        let _guard = LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("bin");
        std::fs::create_dir_all(&fake).unwrap();
        let fake_text = fake.to_string_lossy().into_owned();

        let env: std::collections::HashMap<String, OsString> =
            [("PATH".to_string(), OsString::from("/usr/bin"))]
                .into_iter()
                .collect();
        let read = |key: &str| env.get(key).cloned();
        let written: std::cell::RefCell<Vec<OsString>> = std::cell::RefCell::new(Vec::new());
        let write = |path: &std::ffi::OsStr| {
            written
                .borrow_mut()
                .push(path.to_os_string())
        };

        augment_process_path_with(&[&fake_text], read, write);
        let written = written.borrow().clone();
        assert!(!written.is_empty());
        let joined = written[0].to_string_lossy().into_owned();
        let position = joined.find(&fake_text).unwrap();
        assert!(position < joined.find("/usr/bin").unwrap());

        // 幂等：目录已在 PATH 中则不再新增
        let env2: std::collections::HashMap<String, OsString> = [(
            "PATH".to_string(),
            OsString::from(format!("{fake_text}:/usr/bin")),
        )]
        .into_iter()
        .collect();
        let added2 = augment_process_path_with(
            &[&fake_text],
            |key: &str| env2.get(key).cloned(),
            |_path| {},
        );
        assert!(!added2.contains(&fake_text), "{added2:?}");
    }
}

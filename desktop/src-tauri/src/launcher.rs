//! launcher.py 的 Rust 对应物：终端恢复启动（探测 + 模板 + 分离进程）。

use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct LaunchResult {
    pub ok: bool,
    pub message: String,
    pub pid: Option<u32>,
}

/// 允许恢复启动的 CLI 白名单（对齐 _allowed_executables）
const ALLOWED_EXECUTABLES: &[&str] = &["kimi", "codebuddy", "mcode", "dst", "pi", "opencode", "codex"];

/// Linux 检测列表（wezterm 优先于 x-terminal-emulator，理由见 Python 注释）
#[cfg(not(windows))]
const TERMINALS: &[(&str, &[&str])] = &[
    ("wezterm", &["start", "--cwd", "{workdir}", "--"]),
    ("x-terminal-emulator", &["-e"]),
    ("gnome-terminal", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("kitty", &["--"]),
    ("alacritty", &["-e"]),
    ("foot", &["--"]),
    ("xterm", &["-e"]),
];

#[cfg(windows)]
const TERMINALS: &[(&str, &[&str])] = &[
    ("wt.exe", &["-d", "{workdir}", "cmd", "/k", "{command}"]),
    ("cmd.exe", &["/c", "start", "/D", "{workdir}", "{command}"]),
];

pub struct TerminalLauncher {
    /// SESSION_TRAIL_TERMINAL 显式指定
    pub terminal: Option<String>,
    /// SESSION_TRAIL_TERMINAL_ARGS（JSON 字符串数组）
    pub args_template: Option<Vec<String>>,
}

impl Default for TerminalLauncher {
    fn default() -> Self {
        TerminalLauncher {
            terminal: std::env::var("SESSION_TRAIL_TERMINAL").ok(),
            args_template: None,
        }
    }
}

impl TerminalLauncher {
    pub fn launch(&self, plan: &crate::models::ResumePlan) -> LaunchResult {
        if plan.kind != "cli"
            || plan
                .executable
                .as_deref()
                .map(|executable| !ALLOWED_EXECUTABLES.contains(&executable))
                .unwrap_or(true)
        {
            return LaunchResult {
                ok: false,
                message: "resume.no_verified_path".to_string(),
                pid: None,
            };
        }
        let executable = plan.executable.clone().unwrap_or_default();
        if plan.workdir.is_empty() || !Path::new(&plan.workdir).is_dir() {
            return LaunchResult {
                ok: false,
                message: "resume.workdir_missing".to_string(),
                pid: None,
            };
        }
        let Some(terminal_path) = which(&executable) else {
            return LaunchResult {
                ok: false,
                message: "resume.cli_not_found".to_string(),
                pid: None,
            };
        };
        if plan.args.iter().any(|argument| argument.contains('\0')) {
            return LaunchResult {
                ok: false,
                message: "resume.invalid_args".to_string(),
                pid: None,
            };
        }
        let (terminal, template) = match self.terminal_command() {
            Ok(pair) => pair,
            Err(message) => {
                return LaunchResult {
                    ok: false,
                    message,
                    pid: None,
                }
            }
        };
        let Some(terminal) = terminal else {
            return LaunchResult {
                ok: false,
                message: "resume.no_terminal".to_string(),
                pid: None,
            };
        };
        let _ = terminal_path;
        let command: Vec<String> = std::iter::once(executable)
            .chain(plan.args.iter().cloned())
            .collect();
        let mut arguments: Vec<String> = Vec::new();
        let mut has_command_placeholder = false;
        for item in &template {
            if item == "{command}" {
                has_command_placeholder = true;
                arguments.extend(command.iter().cloned());
            } else if item == "{workdir}" {
                arguments.push(plan.workdir.clone());
            } else {
                arguments.push(item.clone());
            }
        }
        if !has_command_placeholder {
            arguments.extend(command);
        }
        let mut process = Command::new(&terminal);
        process
            .args(&arguments)
            .current_dir(&plan.workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // 新会话脱离当前终端
            process.process_group(0);
        }
        match process.spawn() {
            Ok(child) => LaunchResult {
                ok: true,
                message: "resume.launch_ok".to_string(),
                pid: Some(child.id()),
            },
            Err(_) => LaunchResult {
                ok: false,
                message: "resume.launch_failed".to_string(),
                pid: None,
            },
        }
    }

    /// _terminal_command：显式指定优先（模板可经 SESSION_TRAIL_TERMINAL_ARGS
    /// 覆盖，{command} 至多一个），否则按平台列表探测。
    fn terminal_command(&self) -> Result<(Option<String>, Vec<String>), String> {
        if let Some(name) = &self.terminal {
            let template = match &self.args_template {
                Some(template) => template.clone(),
                None => environment_template()?,
            };
            if template.iter().filter(|item| *item == "{command}").count() > 1 {
                return Err("resume.terminal_config_invalid".to_string());
            }
            return Ok((which(name), template));
        }
        for (name, arguments) in TERMINALS {
            if let Some(found) = which(name) {
                return Ok((
                    Some(found),
                    arguments.iter().map(|item| item.to_string()).collect(),
                ));
            }
        }
        Ok((None, Vec::new()))
    }
}

/// SESSION_TRAIL_TERMINAL_ARGS：JSON 字符串数组（非法即 terminal_config_invalid）
fn environment_template() -> Result<Vec<String>, String> {
    let raw = std::env::var("SESSION_TRAIL_TERMINAL_ARGS").unwrap_or_else(|_| "[]".to_string());
    let parsed: Result<Vec<String>, _> = serde_json::from_str(&raw);
    match parsed {
        Ok(value) => Ok(value),
        Err(_) => Err("resume.terminal_config_invalid".to_string()),
    }
}

pub fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(name);
        #[cfg(windows)]
        let candidate = {
            // PATHEXT 简化处理：直接试原名 + .exe
            if candidate.is_file() {
                candidate
            } else {
                directory.join(format!("{name}.exe"))
            }
        };
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rejects_unverified_or_missing() {
        let launcher = TerminalLauncher {
            terminal: None,
            args_template: None,
        };
        let plan = crate::models::ResumePlan {
            kind: "none".to_string(),
            workdir: "/tmp".to_string(),
            executable: Some("kimi".to_string()),
            args: vec![],
            reason: String::new(),
        };
        assert_eq!(launcher.launch(&plan).message, "resume.no_verified_path");

        let plan = crate::models::ResumePlan {
            kind: "cli".to_string(),
            workdir: "/nonexistent-dir-xyz".to_string(),
            executable: Some("kimi".to_string()),
            args: vec![],
            reason: String::new(),
        };
        assert_eq!(launcher.launch(&plan).message, "resume.workdir_missing");

        let plan = crate::models::ResumePlan {
            kind: "cli".to_string(),
            workdir: "/tmp".to_string(),
            executable: Some("not-a-cli".to_string()),
            args: vec![],
            reason: String::new(),
        };
        // 白名单外可执行文件同样视为未验证路径（对齐 Python 行为）
        assert_eq!(launcher.launch(&plan).message, "resume.no_verified_path");
    }

    #[test]
    fn template_expansion_with_command_placeholder() {
        let dir = tempfile::tempdir().unwrap();
        let stub = dir.path().join("faketerm");
        fs::write(&stub, "#!/bin/sh\nexit 0\n").unwrap();
        make_executable(&stub);
        let stub_path = stub.to_string_lossy().into_owned();
        let fake_cli = dir.path().join("kimi");
        fs::write(&fake_cli, "#!/bin/sh\nexit 0\n").unwrap();
        make_executable(&fake_cli);
        let dir_str = dir.path().to_string_lossy().into_owned();
        std::env::set_var("PATH", format!("{dir_str}:/usr/bin:/bin"));

        let launcher = TerminalLauncher {
            terminal: Some(stub_path.clone()),
            args_template: Some(vec!["--working-dir".to_string(), "{workdir}".to_string()]),
        };
        let plan = crate::models::ResumePlan {
            kind: "cli".to_string(),
            workdir: dir_str.clone(),
            executable: Some("kimi".to_string()),
            args: vec!["--session".to_string(), "s1".to_string()],
            reason: String::new(),
        };
        let result = launcher.launch(&plan);
        assert!(result.ok, "{:?}", result.message);
    }

    fn make_executable(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

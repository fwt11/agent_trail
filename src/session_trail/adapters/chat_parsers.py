"""无头驱动各 Agent CLI 的聊天后端：argv 构造 + stdout 行解析。

每种 CLI 一行一个 JSON 事件（或纯文本行），这里统一转成 ChatEvent。
解析必须防御式：未知行、未知字段一律忽略，绝不抛异常打断会话流。

有状态解析器（claude 的 partial 增量、codex 的累积 item.updated）
通过 create_parser 工厂为每个聊天回合创建独立实例；无状态后端直接
复用纯函数。
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import threading
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

from ..models import ChatEvent


def _user_shell_path_dirs() -> list[str]:
    """从用户 shell 配置解析 PATH 声明（桌面会话拿不到用户 PATH 的兜底）。

    版本管理器（mise/asdf/nvm/volta…）无论怎么变，最终都把自己的 bin
    目录写进 ~/.zshrc / ~/.bashrc / ~/.profile 的 PATH——读配置即可，
    不穷举管理器私有目录。只提取赋值/追加行，绝不执行任何配置内容。
    """
    home = Path.home()
    fragments: list[str] = []
    for rc_name in (".zshrc", ".bashrc", ".profile", ".bash_profile"):
        rc = home / rc_name
        if not rc.is_file():
            continue
        try:
            content = rc.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        for line in content.splitlines():
            stripped = line.strip()
            if stripped.startswith("#"):
                continue
            match = re.match(r"^(?:export\s+)?PATH=(?:\"|')?(.+?)(?:\"|')?$", stripped)
            if not match:
                continue
            value = match.group(1)
            # 处理 $PATH / ${PATH} 前后缀与 ~ 展开
            value = value.replace("${PATH}", "\x00").replace("$PATH", "\x00")
            for part in value.split(":"):
                part = part.strip().strip('"').strip("'")
                if not part or part == "\x00":
                    continue  # 原 PATH 的位置由当前进程 PATH 顶上
                expanded = os.path.expanduser(os.path.expandvars(part))
                if expanded:
                    fragments.append(expanded)
    return fragments


_SHELL_PATH_CACHE: list[str] | None = None
_SHELL_PATH_LOCK = threading.Lock()


def user_path_dirs() -> list[str]:
    """获取"用户眼中的 PATH"目录序列（探测的权威来源）。

    桌面会话启动的托盘/serve 进程只有系统 PATH；用户的真实 PATH 由
    shell 配置动态构造（mise activate 等在交互 shell 里展开），静态
    读取拿不全。因此：
    1. 当前进程 PATH（serve 从 shell 启动的场景直接命中）
    2. 登录交互 shell 的 `env` 输出（一次 ~0.5s，进程内缓存；activate
       /hook 全部生效，版本管理器的权威真相源）
    3. shell 配置里的静态 PATH 声明（shell 求值失败时的兜底）
    绝不执行配置内容之外的东西；探测带超时，失败静默降级。
    """
    global _SHELL_PATH_CACHE
    home = Path.home()
    dirs: list[str] = []
    for segment in os.environ.get("PATH", "").split(os.pathsep):
        if segment and segment not in dirs:
            dirs.append(segment)
    with _SHELL_PATH_LOCK:
        if _SHELL_PATH_CACHE is None:
            shell = os.environ.get("SHELL")
            if not shell:
                # env -i 启动的进程没有 SHELL：从用户数据库取登录 shell。
                try:
                    import pwd

                    shell = pwd.getpwuid(os.getuid()).pw_shell or "/bin/bash"
                except (ImportError, KeyError):
                    shell = "/bin/bash"
            evaluated: list[str] = []
            try:
                result = subprocess.run(
                    [shell, "-l", "-i", "-c", "env"],
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    text=True,
                    timeout=15,
                    check=False,
                )
                if result.returncode == 0:
                    for line in result.stdout.splitlines():
                        if line.startswith("PATH="):
                            evaluated = [
                                segment.strip()
                                for segment in line[5:].split(os.pathsep)
                                if segment.strip()
                            ]
                            break
            except (OSError, subprocess.TimeoutExpired):
                pass  # shell 求值失败：降级到静态解析
            _SHELL_PATH_CACHE = evaluated
        for segment in _SHELL_PATH_CACHE:
            if segment not in dirs:
                dirs.append(segment)
    for segment in _user_shell_path_dirs():
        if segment not in dirs:
            dirs.append(segment)
    dirs.extend([
        str(home / ".local" / "bin"),
        str(home / ".cargo" / "bin"),
        str(home / ".npm-global" / "bin"),
    ])
    return dirs


def resolve_executable(name: str, extra_dirs: tuple[str, ...] = ()) -> str | None:
    """定位可执行文件：进程 PATH → 登录 shell 求值 PATH → 配置声明 → 固定目录。

    命中即在"用户眼中的环境"里可运行——npm 全局包依赖的 node 等同链
    目录随 shell 求值的 PATH 一并就位。返回绝对路径（不经 shell）。
    """
    search_dirs = user_path_dirs()
    search_dirs.extend(extra_dirs)
    for directory in search_dirs:
        candidate = Path(directory) / name
        try:
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return str(candidate)
        except OSError:
            continue
    return None


@dataclass(frozen=True)
class ChatBackend:
    """一种 Agent CLI 的无头驱动方式。

    prompt_via="stdin"：ChatManager 把 prompt 写进 stdin（避开 Windows
    约 32k 字符的命令行上限，也不经过 shell）；"argv" 则把 prompt 作为
    最后一个 argv 元素追加，prompt 长度由 ChatSupport.max_prompt_chars
    封顶（Windows 安全值）。

    create_parser 为每个回合产出独立的行解析器（有状态后端在此隔离状态）。

    acp_command 非空表示该 CLI 原生支持 ACP；acp_command_builder 用于
    依赖环境（npx 适配器/独立二进制）的 ACP 接入，返回 None 时回退
    one-shot。聊天主路径走 ACP 长驻会话（真流式/思考流/工具步骤/模型
    与思考强度与模式切换/交互审批/应用内多轮上下文）。
    """

    executable: str
    build_argv: Callable[[str | None], list[str]]
    create_parser: Callable[[], Callable[[str], ChatEvent | None]]
    prompt_via: str = "stdin"
    acp_command: tuple[str, ...] | None = None
    acp_command_builder: Callable[[], tuple[str, ...] | None] | None = None
    # PATH 之外的可能安装目录（桌面会话进程只有系统 PATH）
    extra_dirs: tuple[str, ...] = field(default_factory=tuple)
    # spawn 时注入的环境变量（如 ZCODE_BIN 指向桌面 App 内置的 zcode.cjs）
    env_extra: dict[str, str] = field(default_factory=dict)

    def resolve_executable(self) -> str | None:
        return resolve_executable(self.executable, self.extra_dirs)

    def resolve_acp_command(self) -> tuple[str, ...] | None:
        if self.acp_command_builder is not None:
            try:
                return self.acp_command_builder()
            except Exception:
                return None
        return self.acp_command


def _json_dict(raw: str) -> dict | None:
    try:
        value = json.loads(raw)
    except (json.JSONDecodeError, UnicodeDecodeError):
        return None
    return value if isinstance(value, dict) else None


def _blocks_text(content: object) -> str:
    """从 content 块数组里拼接文本块；字符串直接返回。"""
    if isinstance(content, str):
        return content
    if not isinstance(content, list):
        return ""
    parts: list[str] = []
    for block in content:
        if not isinstance(block, dict):
            continue
        text = block.get("text")
        if isinstance(text, str) and text:
            parts.append(text)
    return "\n".join(parts)


def _stateless(parse: Callable[[str], ChatEvent | None]) -> Callable[[], Callable[[str], ChatEvent | None]]:
    return lambda: parse


# --- claude-code -----------------------------------------------------------
# `claude -p --output-format stream-json --verbose --include-partial-messages`：
# stdin 收 prompt；stream_event 行携带 token 级增量（真流式），assistant 行
# 是完整消息（已发过增量时跳过，避免重复渲染），result 行带最终 session_id。


def _claude_argv(resume_ref: str | None) -> list[str]:
    argv = [
        "claude", "-p",
        "--output-format", "stream-json",
        "--verbose",
        "--include-partial-messages",
    ]
    if resume_ref:
        argv += ["--resume", resume_ref]
    return argv


class _ClaudeStreamParser:
    def __init__(self) -> None:
        self._partial_pending = False
        # 被动捕获的额度事件（push-only：绝不主动探测），由 ChatManager
        # 在回合结束时读取并落盘 quota store。
        self.rate_limit_event: dict | None = None

    def __call__(self, raw: str) -> ChatEvent | None:
        value = _json_dict(raw)
        if value is None:
            return None
        kind = value.get("type")
        if kind == "rate_limit_event":
            self.rate_limit_event = value
            return None
        if kind == "stream_event":
            event = value.get("event")
            if not isinstance(event, dict):
                return None
            if event.get("type") == "content_block_delta":
                delta = event.get("delta")
                if isinstance(delta, dict) and delta.get("type") == "text_delta":
                    text = delta.get("text")
                    if isinstance(text, str) and text:
                        self._partial_pending = True
                        return ChatEvent(type="text", text=text, delta=True)
            return None
        if kind == "assistant":
            message = value.get("message")
            text = _blocks_text(message.get("content") if isinstance(message, dict) else None)
            had_partial = self._partial_pending
            self._partial_pending = False
            if text and not had_partial:
                return ChatEvent(type="text", text=text)
            if had_partial:
                # 一条消息的增量结束：通知分段（后续增量属于下一条消息）。
                return ChatEvent(type="segment_end")
            return None
        if kind == "result":
            session_ref = value.get("session_id")
            session_ref = str(session_ref) if session_ref else None
            if value.get("is_error"):
                return ChatEvent(
                    type="error",
                    text=str(value.get("result") or "agent reported an error"),
                    session_ref=session_ref,
                )
            return ChatEvent(type="done", text=str(value.get("result") or ""), session_ref=session_ref)
        return None


def _claude_chat_backend() -> ChatBackend:
    return ChatBackend(
        executable="claude",
        build_argv=_claude_argv,
        create_parser=_ClaudeStreamParser,
        prompt_via="stdin",
        # 官方适配器 claude-agent-acp（Anthropic/Zed/JetBrains，registry
        # 确认为二进制分发）：PATH 中存在即走 ACP 主通道，否则回退 one-shot。
        acp_command_builder=lambda: ("claude-agent-acp",)
        if shutil.which("claude-agent-acp")
        else None,
    )


# --- codex -----------------------------------------------------------------
# `codex exec --json <prompt>`（argv 传 prompt）；恢复用
# `codex exec resume <id> --json <prompt>`。新版事件流里 agent_message 会
# 经 item.updated 逐次给出"到目前为止"的完整文本（累积型），最终由
# item.completed 收口；旧版只有 item.completed。


def _codex_argv(resume_ref: str | None) -> list[str]:
    # --skip-git-repo-check：非 git 目录（如临时目录）里 codex 直接拒绝
    # 运行（exit 1），聊天线程的工作目录不该有这个门槛。
    argv = ["codex", "exec", "--skip-git-repo-check"]
    if resume_ref:
        argv += ["resume", resume_ref]
    argv += ["--json"]
    return argv


class _CodexEventParser:
    def __init__(self) -> None:
        self._saw_updates = False

    def __call__(self, raw: str) -> ChatEvent | None:
        value = _json_dict(raw)
        if value is None:
            return None
        kind = value.get("type")
        if kind == "thread.started":
            thread_id = value.get("thread_id")
            return ChatEvent(type="text", text="", session_ref=str(thread_id) if thread_id else None)
        if kind in ("item.updated", "item.delta", "item.completed"):
            item = value.get("item")
            if not isinstance(item, dict):
                return None
            # 新版 codex CLI 的 item 用 "type" 字段（agent_message 直带
            # text），旧版用 "item_type"——两种格式都认。
            item_kind = item.get("item_type") or item.get("type")
            if item_kind == "agent_message":
                text = str(item.get("text") or "")
                if not text:
                    return None
                if kind == "item.completed":
                    # 流式增量已发过则整段替换，否则追加
                    return ChatEvent(type="text", text=text, replace=self._saw_updates)
                self._saw_updates = True
                return ChatEvent(type="text", text=text, replace=True)
            return None
        if kind in ("turn.failed", "error"):
            message = value.get("message") or value.get("error") or "agent failed"
            return ChatEvent(type="error", text=str(message))
        return None


def _codex_chat_backend() -> ChatBackend:
    return ChatBackend(
        executable="codex",
        build_argv=_codex_argv,
        create_parser=_CodexEventParser,
        prompt_via="argv",
        # 官方适配器 @agentclientprotocol/codex-acp（registry 确认为 npx
        # 分发，需 Node）；二进制安装的 codex-acp 优先。
        acp_command_builder=lambda: ("codex-acp",)
        if shutil.which("codex-acp")
        else ("npx", "-y", "@agentclientprotocol/codex-acp")
        if shutil.which("npx") and shutil.which("codex")
        else None,
    )


# --- opencode --------------------------------------------------------------
# `opencode run <prompt>` 输出纯文本（非 JSON 事件流），逐行透传；
# `--session <id>` 续聊。session_ref 无法从 stdout 可靠取得，续聊能力
# 依赖 CLI 自身，MVP 阶段每次新开。


def _opencode_argv(resume_ref: str | None) -> list[str]:
    argv = ["opencode", "run"]
    if resume_ref:
        argv += ["--session", resume_ref]
    return argv


def _opencode_parse(raw: str) -> ChatEvent | None:
    # opencode run 的 stdout 是一条连续的输出流，行与行之间直接续写。
    return ChatEvent(type="text", text=raw + "\n", delta=True)


def _opencode_chat_backend() -> ChatBackend:
    return ChatBackend(
        executable="opencode",
        build_argv=_opencode_argv,
        create_parser=_stateless(_opencode_parse),
        prompt_via="argv",
        extra_dirs=(
            str(Path.home() / ".local" / "share" / "opencode" / "bin"),
            "/opt/OpenCode/resources",
            str(Path("/usr/local/bin")),
        ),
        # `opencode acp`：官方 ACP 服务（agentclientprotocol.com registry
        # 确认，v2.4.2 起原生支持）。
        acp_command=("opencode", "acp"),
    )


# --- codebuddy -------------------------------------------------------------
# 官方 ACP registry 确认：npx @tencent-ai/codebuddy-code --acp，即 CLI 的
# `codebuddy --acp`（用户已在 Zed 中实测可用）。one-shot 回退为 CC 风格
# 的 `-p/--output-format stream-json`（resume `--resume <id>` 真机验证过），
# 事件流防御式复用 claude 解析器。


def _codebuddy_argv(resume_ref: str | None) -> list[str]:
    argv = ["codebuddy"]
    if resume_ref:
        argv += ["--resume", resume_ref]
    argv += ["--output-format", "stream-json", "-p"]
    return argv


def _codebuddy_chat_backend() -> ChatBackend:
    return ChatBackend(
        executable="codebuddy",
        build_argv=_codebuddy_argv,
        create_parser=_ClaudeStreamParser,
        prompt_via="argv",
        acp_command=("codebuddy", "--acp"),
    )


# --- kimi-code -------------------------------------------------------------
# 真机 2026-11-28 验证（kimi 2.8.1）：
#   `kimi -p <prompt> --output-format stream-json`
#   事件形如 {"role":"assistant","content":"收到"} 与
#   {"role":"meta","type":"session.resume_hint","session_id":"session_…"}；
#   续聊用 `kimi -p <prompt> --session <id> --output-format stream-json`。
#   无增量事件（整条消息一次性输出，真机 16.8s 单行确认）；前端用
#   打字机渐显补足观感。
# -p 是带值选项，不能把 prompt 追加到末尾之后，故把 "-p" 放在 argv 末尾，
# 由 ChatManager 把 prompt 作为最后一个 argv 元素紧跟其后。


def _kimi_argv(resume_ref: str | None) -> list[str]:
    argv = ["kimi"]
    if resume_ref:
        argv += ["--session", resume_ref]
    argv += ["--output-format", "stream-json", "-p"]
    return argv


def _kimi_parse(raw: str) -> ChatEvent | None:
    value = _json_dict(raw)
    if value is None:
        return None
    role = value.get("role")
    if role == "assistant":
        content = value.get("content")
        if isinstance(content, str) and content:
            return ChatEvent(type="text", text=content)
        if isinstance(content, list):
            parts = [
                str(block.get("text"))
                for block in content
                if isinstance(block, dict) and block.get("text")
            ]
            if parts:
                return ChatEvent(type="text", text="\n".join(parts))
        return None
    if role == "meta" and value.get("type") == "session.resume_hint":
        session_id = value.get("session_id")
        return ChatEvent(type="text", text="", session_ref=str(session_id) if session_id else None)
    return None


def _kimi_chat_backend() -> ChatBackend:
    return ChatBackend(
        executable="kimi",
        build_argv=_kimi_argv,
        create_parser=_stateless(_kimi_parse),
        prompt_via="argv",
        extra_dirs=(str(Path.home() / ".kimi-code" / "bin"),),
        # `kimi acp`：官方 ACP 服务（真机 2026-11-28 全能力实证——真流式/
        # 思考流/工具步骤/模型与思考强度与模式 set_config_option/恢复）。
        acp_command=("kimi", "acp"),
    )


# --- minimax-code ----------------------------------------------------------
# `mcode acp`：官方 ACP 服务（官方文档 code.minimax.io/docs/cli/reference
# 确认，与 kimi 同款接入；本机未装 CLI，真机验证待用户环境）。
# one-shot 回退用 `mcode exec --output-format stream-json`（官方文档确认
# 存在）；其事件流为 plain dict stream-json，防御式复用 codex 解析器，
# 形状不匹配的行会被忽略，不影响 ACP 主路径。


def _mcode_argv(resume_ref: str | None) -> list[str]:
    argv = ["mcode", "exec", "--output-format", "stream-json"]
    if resume_ref:
        argv += ["--resume", resume_ref]
    return argv


def _mcode_chat_backend() -> ChatBackend:
    return ChatBackend(
        executable="mcode",
        build_argv=_mcode_argv,
        create_parser=_CodexEventParser,
        prompt_via="argv",
        acp_command=("mcode", "acp"),
    )


# --- zcode ------------------------------------------------------------
# ZCode 桌面 App 不暴露 ACP 服务端，但社区适配器 zcode-acp-server
# （william0wang/zcode-acp，npm）驱动官方无头 harness
# `zcode app-server --stdio`（内置于桌面 App 的 glm/zcode.cjs）桥接为
# ACP——继承会话恢复/交互审批/skills。PATH 上通常没有 zcode CLI，需要
# 定位 zcode.cjs（AppImage 固定挂载 + deb/arch 安装路径）并让桥接层
# 经 ZCODE_BIN 找到它。


def _zcode_cjs_candidates() -> list[Path]:
    home = Path.home()
    appimage_mount = Path("/tmp/.mount_ZCode.uX95Lm")
    mounts = sorted(Path("/tmp").glob(".mount_ZCode*/resources/glm/zcode.cjs"))
    return [
        *mounts,
        Path("/opt/ZCode/resources/glm/zcode.cjs"),
        Path("/usr/lib/zcode/glm/zcode.cjs"),
        home / "Applications/ZCode/resources/glm/zcode.cjs",
        home / ".local/share/ZCode/resources/glm/zcode.cjs",
    ]


def _zcode_bin_env() -> dict[str, str] | None:
    """定位 zcode.cjs 并返回 ZCODE_BIN 注入的环境；找不到返回 None。"""
    override = os.environ.get("ZCODE_BIN")
    if override and Path(override).is_file():
        return {"ZCODE_BIN": override}
    for candidate in _zcode_cjs_candidates():
        try:
            if candidate.is_file():
                return {"ZCODE_BIN": str(candidate)}
        except OSError:
            continue
    return None


def _zcode_acp_command() -> tuple[str, ...] | None:
    """zcode ACP 通道：npx zcode-acp-server（需 Node）+ ZCODE_BIN 注入。

    桥接层内部再启动官方 `zcode app-server --stdio`（ZCODE_BIN 指向
    桌面 App 内置的 zcode.cjs）。Node/npx 任一缺失则返回 None（回退
    跳回终端）。
    """
    env = _zcode_bin_env()
    if env is None:
        return None
    node = resolve_executable("node")
    if node is None:
        return None
    npx_path = Path(node).parent / "npx"
    if not npx_path.is_file():
        return None
    return (str(npx_path), "-y", "zcode-acp-server")


def _zcode_chat_backend() -> ChatBackend:
    bin_env = _zcode_bin_env() or {}
    return ChatBackend(
        executable="zcode",
        build_argv=lambda resume_ref: ["zcode"],
        create_parser=_stateless(lambda raw: None),
        prompt_via="argv",
        acp_command_builder=_zcode_acp_command,
        env_extra=bin_env,
    )


CHAT_BACKENDS: dict[str, ChatBackend] = {
    "claude-code": _claude_chat_backend(),
    "codex": _codex_chat_backend(),
    "opencode": _opencode_chat_backend(),
    "kimi-code": _kimi_chat_backend(),
    "minimax-code": _mcode_chat_backend(),
    "codebuddy": _codebuddy_chat_backend(),
    "zcode": _zcode_chat_backend(),
}

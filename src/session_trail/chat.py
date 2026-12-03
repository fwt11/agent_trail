"""应用内聊天：双通道驱动各 Agent CLI。

- ACP 通道（主路径）：一个线程对应一个 ACP 会话（kimi 原生；claude/codex
  经官方/社区适配器），获得真流式、思考流、工具步骤、模型/思考强度/模式
  切换、应用内多轮上下文与交互审批。
- one-shot 通道（回退）：无头 `-p` 模式单轮驱动，适用于暂无 ACP 的 CLI。

安全模型（与 launcher.py 同源）：
- 只用 argv 数组启动白名单内的可执行文件，prompt 经 stdin 或单个 argv
  元素直传，绝不经过 shell
- cwd 必须存在；并发任务上限 4；one-shot 600s 墙钟超时
- ACP 子进程独立进程组；空闲 10 分钟自动回收
"""

from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import threading
import time
import uuid
from datetime import datetime, timezone
from pathlib import Path

from .acp import AcpClient, AcpError
from .adapters.base import BaseAdapter
from .adapters.chat_parsers import CHAT_BACKENDS, ChatBackend
from .models import ChatThread
from .store import LocalStore

MAX_CONCURRENT_TASKS = 4
MAX_USER_ATTACHMENTS = 8
TASK_TIMEOUT_SECONDS = 600.0
CANCEL_GRACE_SECONDS = 8.0
DEFAULT_MAX_PROMPT_CHARS = 8000
TITLE_MAX_CHARS = 60
# 系统自动注入的上下文附件文件名（与用户本轮上传/拖入附件区分，不滚雪球写进后续用户消息）
SYSTEM_SEED_NAMES = frozenset({"handoff.md", "transcript.md", "overlay-context.md", "thread-history.md"})
# 系统交接提示（起始页 handoff / 会话视图 / 换 Agent 三处 builder 生成）的
# 共同标记：这类提示只落库展示、不单独发模型，start_turn 并入 prompt 时靠它识别。
HANDOFF_NOTE_MARK = "请先阅读附件"
# 已结束任务在注册表里保留一段时间：SSE 晚到也能重放（断线重连同理）。
TASK_RETENTION_SECONDS = 900.0
TASK_RETENTION_MAX = 64
# ACP 会话空闲回收：线程 10 分钟无活动即关闭 agent 子进程。
ACP_IDLE_SECONDS = 600.0
ACP_REAP_INTERVAL = 60.0
APPROVAL_TIMEOUT_SECONDS = 300.0


class ChatError(Exception):
    """对外可读的聊天请求失败原因（HTTP 409/400 的 message）。"""


def _user_env() -> dict[str, str]:
    """子进程环境：继承当前环境 + 用户 shell 求值的 PATH。

    npm 全局包启动器（mcode/codex 等）依赖 node 在 PATH——托盘/serve
    进程的裸系统 PATH 跑不了它们；登录 shell 求值出的完整 PATH 注入
    后，版本管理器管理的运行时全部就位。
    """
    from .adapters.chat_parsers import user_path_dirs

    env = dict(os.environ)
    dirs = user_path_dirs()
    if dirs:
        env["PATH"] = os.pathsep.join(dirs)
    return env


def _content_blocks(prompt: str, attachments: list[dict]) -> list[dict]:
    """构建 ACP session/prompt 内容块：文本在前、附件 resource_link 在后。

    排序即缓存策略（Orbital 三段式 prompt_builder 的等价原则）：本会话
    内不变的部分（文本指令、稳定路径引用）在前，易变内容永远追加在尾部
    ——provider 的前缀缓存按内容前缀命中，顺序颠倒会打爆缓存。
    附件一律传本机绝对路径（kind=path 零拷贝引用原文件；kind=upload
    已由 server 落盘）——agent 用自己的读取工具打开，服务器不复制图片。
    """
    blocks: list[dict] = [{"type": "text", "text": prompt}]
    if attachments:
        # resource_link 并非所有 ACP agent 都支持（最小实现会静默丢弃非文本
        # 块，模型便只知道用户一句话、无处找附件）：与 one-shot 通道的
        # 「[附件文件]」惯例一致，把本机绝对路径再以纯文本块给一份。
        lines = "\n".join(f"- {att['path']}" for att in attachments)
        blocks.append({"type": "text", "text": f"[附件文件]\n{lines}"})
    for att in attachments:
        uri = Path(att["path"]).resolve().as_uri()
        blocks.append({
            "type": "resource_link",
            "uri": uri,
            "name": att.get("name") or Path(att["path"]).name,
        })
    return blocks


# 长会话治理：单线程消息超过该数量后，在事件流打 compaction 触发点标记
# （第一期只记录触发点供后续摘要策略使用；策略本身后定）。
HISTORY_COMPACTION_THRESHOLD = 200


def save_upload(uploads_dir: Path, thread_id: str, name: str, data: bytes) -> Path:
    """把上传内容落盘到 chat_uploads/<线程>/ 并返回路径（跨机场景专用）。"""
    import re as _re

    safe_name = _re.sub(r"[^\w.\-\u4e00-\u9fff]+", "_", name or "file")[-120:] or "file"
    directory = uploads_dir / thread_id
    directory.mkdir(parents=True, exist_ok=True)
    target = directory / f"{uuid.uuid4().hex[:8]}-{safe_name}"
    target.write_bytes(data)
    return target


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat()


class _TurnBase:
    """一个聊天回合的共享事件流：按游标重放，不消费元素。"""

    def __init__(self) -> None:
        self.task_id = uuid.uuid4().hex
        self.thread_id = ""
        self.condition = threading.Condition()
        self.events: list[dict] = []
        self.finished_at: float | None = None
        self.assistant_text: list[str] = []
        self.thought_text: list[str] = []
        # 按时间顺序记录的完整过程块（thought / tool / text），回合结束随消息落库
        self.blocks: list[dict] = []
        self._cancel = threading.Event()

    @property
    def is_finished(self) -> bool:
        return self.finished_at is not None

    def _record_block(self, event: dict) -> None:
        kind = event.get("type")
        if kind == "thought" and event.get("text"):
            chunk = str(event["text"])
            self.thought_text.append(chunk)
            if self.blocks and self.blocks[-1].get("type") == "thought":
                self.blocks[-1]["text"] += chunk
            else:
                self.blocks.append({"type": "thought", "text": chunk})
        elif kind == "tool" and isinstance(event.get("tool"), dict):
            tool = event["tool"]
            call_id = str(tool.get("toolCallId") or "")
            existing = None
            if call_id:
                for blk in self.blocks:
                    if blk.get("type") == "tool" and blk.get("toolCallId") == call_id:
                        existing = blk
                        break
            if existing is not None:
                if tool.get("title"):
                    existing["title"] = str(tool["title"])
                if tool.get("kind"):
                    existing["kind"] = str(tool["kind"])
                if tool.get("status"):
                    existing["status"] = str(tool["status"])
            else:
                self.blocks.append({
                    "type": "tool",
                    "toolCallId": call_id,
                    "title": str(tool.get("title") or ""),
                    "kind": str(tool.get("kind") or ""),
                    "status": str(tool.get("status") or "pending"),
                })
        elif kind == "text" and event.get("text"):
            chunk = str(event["text"])
            if self.blocks and self.blocks[-1].get("type") == "text":
                if event.get("replace"):
                    self.blocks[-1]["text"] = chunk
                elif event.get("delta"):
                    self.blocks[-1]["text"] += chunk
                else:
                    self.blocks[-1]["text"] += "\n\n" + chunk
            else:
                self.blocks.append({"type": "text", "text": chunk})

    def _emit(self, event: dict) -> None:
        self._record_block(event)
        with self.condition:
            self.events.append(event)
            self.condition.notify_all()

    def finish(self) -> None:
        with self.condition:
            self.finished_at = time.monotonic()
            self.condition.notify_all()


class ChatManager:
    def __init__(
        self,
        store: LocalStore,
        adapters: list[BaseAdapter],
        uploads_dir: str | Path | None = None,
        memory_enabled: bool = True,
        probe_configs: bool = True,
    ) -> None:
        self.store = store
        self.adapters = list(adapters)
        self.uploads_dir = Path(uploads_dir) if uploads_dir else None
        self.memory_enabled = memory_enabled
        # 单元测试置 False：stub 隔离环境里探测真实 agent 会串台
        # （stub codex 在 PATH 上会让 acp_command_builder 误判可用）。
        self.probe_configs = probe_configs
        self.data_dir = self.uploads_dir.parent if self.uploads_dir else None
        self._turns: dict[str, _TurnBase] = {}
        self._starting_threads: set[str] = set()
        self._acp_clients: dict[str, tuple[AcpClient, float]] = {}
        self._thread_init_locks: dict[str, threading.Lock] = {}
        self._needs_history_recovery: set[str] = set()
        # approval_id → (thread_id, decided_event, decision_dict)
        self._approvals: dict[str, tuple[str, threading.Event, dict]] = {}
        # 每个来源最近一次会话的 configOptions（模型/思考强度/模式选项），
        # 供起始页在会话建立前渲染选择器。磁盘缓存让切换 agent 时 chips
        # 立即显示（真实获取异步刷新）。
        self._config_cache: dict[str, list[dict]] = {}
        self._config_cache_path = (
            (Path(uploads_dir).parent / "config-cache.json")
            if uploads_dir
            else Path.home() / ".session-trail" / "config-cache.json"
        )
        self._load_config_cache()
        # 起始页选中 agent 即预建的 ACP 会话（cwd=home）：发送时若线程
        # 工作目录一致则直接复用，避免"发消息后才出现配置/才建会话"。
        self._pending_sessions: dict[str, tuple[AcpClient, float]] = {}
        self._prefetching: set[str] = set()
        self._acp_lock = threading.Lock()
        self._lock = threading.Lock()
        self._reaper = threading.Thread(target=self._reap_loop, daemon=True, name="acp-reaper")
        self._reaper.start()
        self.prefetch_all_configs()

    # ---- configOptions 磁盘缓存（切换 agent 时 chips 立即显示） ----

    def _load_config_cache(self) -> None:
        try:
            data = json.loads(self._config_cache_path.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                self._config_cache = data
        except (OSError, json.JSONDecodeError, UnicodeDecodeError):
            pass  # 首次运行/缓存损坏：空缓存，等首次会话填充

    def _save_config_cache(self) -> None:
        try:
            self._config_cache_path.parent.mkdir(parents=True, exist_ok=True)
            self._config_cache_path.write_text(
                json.dumps(self._config_cache, ensure_ascii=False), encoding="utf-8"
            )
        except OSError:
            pass  # 缓存写失败不影响功能（下次会话再写）

    # ---- 能力盘点 ----

    def capabilities(self) -> list[dict]:
        return [
            {
                "source": source,
                "executable": backend.executable,
                "available": backend.resolve_executable() is not None,
                "acp": backend.acp_command is not None or backend.acp_command_builder is not None,
            }
            for source, backend in CHAT_BACKENDS.items()
        ]

    def thread_config(self, thread_id: str) -> list[dict]:
        """该线程的 configOptions（模型/思考强度/模式选择器数据源）。

        活跃会话直接读；无活跃会话时惰性重建（与发消息同一链路），
        保证托盘重启/空闲回收后 chips 依然可得。
        """
        client = self._acp_client(thread_id)
        if client is not None:
            return client.config_options
        thread = self.store.get_thread(thread_id)
        if thread is None:
            return []
        backend = CHAT_BACKENDS.get(thread.source)
        if backend is None or backend.resolve_acp_command() is None:
            return []
        try:
            client = self._ensure_acp_client(thread, backend.resolve_acp_command())
            return client.config_options
        except AcpError:
            return []

    def source_config(self, source: str) -> list[dict]:
        """该来源最近一次会话的 configOptions 缓存（起始页用）。"""
        return self._config_cache.get(source, [])

    @staticmethod
    def _acp_env(backend: ChatBackend | None) -> dict[str, str]:
        """ACP 子进程环境：用户 shell 求值的 PATH + 各家注入项（如 ZCODE_BIN）。

        prefetch 曾漏注入导致 mise 系 agent（mcode/codebuddy/opencode）与
        npx 桥（zcode）的后台预取全部 FileNotFoundError——配置 chips 因此
        长期为空。
        """
        env = _user_env()
        if backend is not None and backend.env_extra:
            env.update(backend.env_extra)
        return env

    def prefetch_session(self, source: str) -> None:
        """选中 agent 后台预建 ACP 会话：配置选项立即就绪，发送时复用。"""
        backend = CHAT_BACKENDS.get(source)
        if backend is None:
            return
        if backend.resolve_executable() is None:
            return
        command = backend.resolve_acp_command()
        if command is None:
            return
        with self._acp_lock:
            entry = self._pending_sessions.get(source)
            if entry is not None and entry[0].alive:
                self._pending_sessions[source] = (entry[0], time.monotonic())
                return
            if source in self._prefetching:
                return
            self._prefetching.add(source)
        threading.Thread(target=self._prefetch_sync, args=(source, command, backend),
                         daemon=True, name="acp-prefetch").start()

    def _prefetch_sync(self, source: str, command: tuple[str, ...],
                       backend: ChatBackend) -> None:
        """预建的同步体：启动 ACP、取配置、登记待复用会话。失败静默。"""
        try:
            client = AcpClient(
                command=list(command),
                env=self._acp_env(backend),
                cwd=str(Path.home()),
                on_update=lambda update: None,  # 无活动回合，更新即弃
                on_permission=lambda params: {"outcome": {"outcome": "cancelled"}},
                on_closed=lambda: None,
            )
            client.start()
            client.new_session(str(Path.home()))
            if client.config_options:
                self._config_cache[source] = client.config_options
                self._save_config_cache()  # 随取随存：serve 重启后 chips 立即可用
            with self._acp_lock:
                self._pending_sessions[source] = (client, time.monotonic())
        except AcpError:
            pass  # 预建失败静默：发送时按正常路径建会话并如实报错
        finally:
            with self._acp_lock:
                self._prefetching.discard(source)

    def prefetch_all_configs(self) -> None:
        """serve 启动后串行补齐缺失来源的配置缓存（每个约 1-3 秒）。

        只补空缺：已缓存的来源不再探测（启动零开销，也避免每次开机
        重复 npx 拉包）；agent 升级后的刷新由选中该 agent 时的后台
        config-refresh 完成（前端 3.5 秒后对比换新）。
        """
        if not self.probe_configs:
            return

        def _work() -> None:
            for source, backend in CHAT_BACKENDS.items():
                if self._config_cache.get(source):
                    continue  # 已有缓存：启动不重复探测
                if backend.resolve_executable() is None:
                    continue
                command = backend.resolve_acp_command()
                if command is None:
                    continue
                with self._acp_lock:
                    if source in self._prefetching:
                        continue
                    self._prefetching.add(source)
                self._prefetch_sync(source, command, backend)
        threading.Thread(target=_work, daemon=True, name="acp-prefetch-all").start()

    # ---- 线程管理 ----

    def create_thread(
        self,
        source: str,
        workdir: str | None,
        title: str | None,
        config: dict[str, str] | None = None,
        respect_quota: bool = False,
    ) -> ChatThread:
        from .quota import prefer_not_limited

        backend = CHAT_BACKENDS.get(source)
        if backend is None:
            raise ChatError("chat unsupported for source")
        if backend.resolve_executable() is None:
            raise ChatError("executable not found")
        if respect_quota and self.data_dir:
            fallback = prefer_not_limited([source], self.data_dir)
            if fallback is None:
                raise ChatError(f"{source} is currently rate-limited")
        directory = Path(workdir).expanduser() if workdir else Path.home()
        if not directory.is_dir():
            raise ChatError("workdir does not exist")
        now = utc_now()
        thread = ChatThread(
            id=uuid.uuid4().hex,
            source=source,
            title=(title or "").strip()[:TITLE_MAX_CHARS] or "New chat",
            workdir=str(directory),
            created_at=now,
            updated_at=now,
            config=dict(config) if config else {},
        )
        self.store.create_thread(thread)
        return thread

    def create_handoff_thread(
        self,
        source_session: str,
        target_source: str,
        workdir: str | None,
        polish: bool = False,
    ) -> dict:
        """从源会话/线程生成交接文档并派生目标 agent 的新线程。

        parent_ref 溯源；简报与全量记录落盘为新线程的 chat_uploads；
        种子用户消息（带 resource_link 附件）入库但不自动发送。
        """
        from .handoff import HandoffResult, build_handoff, build_handoff_from_thread

        backend = CHAT_BACKENDS.get(target_source)
        if backend is None:
            raise ChatError("chat unsupported for target source")
        if backend.resolve_executable() is None:
            raise ChatError(f"{backend.executable} not found")

        parent_ref: str | None = None
        result = None
        session = None
        polish_note = None
        if source_session and ":" in source_session:
            source, session_id = source_session.split(":", 1)
            if source == "__thread__":
                thread = self.store.get_thread(session_id)
                if thread is None:
                    raise ChatError("thread not found")
                parent_ref = f"{thread.source}:{thread.id}"
                workdir = workdir or thread.workdir
                result = build_handoff_from_thread(self.store, thread, target_source)
            else:
                session = self.store.get_session(source, session_id)
                if session is None:
                    raise ChatError("session not found")
                parent_ref = f"{source}:{session_id}"
                workdir = workdir or session.workdir
                adapter = next((item for item in self.adapters if item.source == source), None)
                result = build_handoff(self.store, [item for item in self.adapters], session, target_source)
        else:
            raise ChatError("invalid source session")

        # 润色开关（Orbital 无等价物，用户要求的可选增强）：源 agent 可用
        # 且支持 one-shot -p 时，让它自己写一段状态总结替换机械简报的
        # "最近对话"段。失败/超时静默回退并如实标注。
        if polish:
            polished = self._try_polish(source, session, result.brief)
            if polished:
                result = HandoffResult(
                    brief=polished,
                    transcript=result.transcript,
                    stats={**result.stats, "polished": True},
                )
            else:
                polish_note = "源 agent 不可用或润色失败，已使用机械简报。"
                result = HandoffResult(
                    brief=result.brief.replace(
                        "## 最近对话（末尾部分）",
                        f"> {polish_note}\n\n## 最近对话（末尾部分）",
                        1,
                    ),
                    transcript=result.transcript,
                    stats={**result.stats, "polished": False, "polish_note": polish_note},
                )

        directory = Path(workdir).expanduser() if workdir else Path.home()
        if not directory.is_dir():
            raise ChatError("workdir does not exist")

        if session is not None:
            base_title = session.title or f"{session.source} 会话 {session.session_id[:12]}"
        else:
            base_title = thread.title or "对话线程"
        title = f"[交接] {base_title}"
        now = utc_now()
        thread = ChatThread(
            id=uuid.uuid4().hex,
            source=target_source,
            title=title[:TITLE_MAX_CHARS],
            workdir=str(directory),
            created_at=now,
            updated_at=now,
            parent_ref=parent_ref,
        )
        self.store.create_thread(thread)

        uploads = (self.uploads_dir or Path.home() / ".session-trail" / "chat_uploads") / thread.id
        uploads.mkdir(parents=True, exist_ok=True)
        brief_path = uploads / "handoff.md"
        transcript_path = uploads / "transcript.md"
        brief_path.write_text(result.brief, encoding="utf-8")
        transcript_path.write_text(result.transcript, encoding="utf-8")

        # 项目记忆三件套：交接驱动初始化（不覆盖已有）+ TASKS 追加。
        memory_created: list[str] = []
        if self.memory_enabled and session is not None:
            try:
                from .project_memory import (
                    append_task_notes,
                    initialize_memory,
                    sync_native_memory,
                )

                created_paths = initialize_memory(directory, f"{session.source} {session.session_id[:12]}", result.brief)
                memory_created = [p.name for p in created_paths]
                # 记忆桥：三件套引用段注入各 agent 原生记忆文件（AGENTS.md 等），
                # 接管 agent 每次会话自动读到——跨 agent 记忆连续性的关键一环。
                sync_native_memory(directory)
                todos = result.stats.get("todos", 0)
                if todos:
                    append_task_notes(
                        directory,
                        [f"处理源会话遗留的 {todos} 条待办（详见交接简报）"],
                        f"{session.source}",
                    )
            except OSError:
                pass  # 记忆写入失败不阻断交接

        prompt = (
            "这是一个从其他 agent 交接过来的任务。请先阅读附件 handoff.md（交接简报）"
            "了解任务背景与待办，需要细节时阅读 transcript.md（全量对话记录）。"
            "然后检查工作区当前状态，按待办继续推进。"
        )
        attachments = [
            {"kind": "upload", "name": "handoff.md", "path": str(brief_path), "mime": "text/markdown"},
            {"kind": "upload", "name": "transcript.md", "path": str(transcript_path), "mime": "text/markdown"},
        ]
        self.store.append_chat_message(thread.id, "user", prompt, utc_now(), attachments=attachments)
        return {
            "thread": thread,
            "stats": {**result.stats, "memory_created": memory_created},
            "brief_path": str(brief_path),
            "transcript_path": str(transcript_path),
        }

    def create_overlay_thread(
        self,
        target_source: str,
        workdir: str | None,
        layers: list[dict] | None = None,
        title: str | None = None,
    ) -> dict:
        """会话视图：以其他 agent 在本目录的历史为只读底层派生新线程。

        底层缺省自动收集（最近优先，≤5 层，排除目标 agent 自己——它能走
        原生 resume）；合成上下文落盘并经种子消息 resource_link 注入；
        overlay_ref 声明底层供 UI 混排与刷新。
        """
        from .handoff import auto_layers, build_overlay

        backend = CHAT_BACKENDS.get(target_source)
        if backend is None:
            raise ChatError("chat unsupported for target source")
        if backend.resolve_executable() is None:
            raise ChatError(f"{backend.executable} not found")
        directory = Path(workdir).expanduser() if workdir else Path.home()
        if not directory.is_dir():
            raise ChatError("workdir does not exist")
        if layers is None:
            layers = auto_layers(self.store, target_source, str(directory))
        layers = [item for item in layers if item.get("kind") in ("session", "thread")]
        if not layers:
            raise ChatError("no underlay layers for this workdir")
        result = build_overlay(self.store, self.adapters, layers, str(directory), target_source)

        primary = layers[0]
        parent_ref = (
            f"{primary.get('source')}:{primary.get('session_id')}"
            if primary.get("kind") == "session"
            else None
        )
        now = utc_now()
        base_title = (title or "").strip() or "项目视图"
        overlay_json = json.dumps(
            {"layers": layers, "materialized_at": result.stats.get("as_of")},
            ensure_ascii=False,
        )
        thread = ChatThread(
            id=uuid.uuid4().hex,
            source=target_source,
            title=f"[视图] {base_title}"[:TITLE_MAX_CHARS],
            workdir=str(directory),
            created_at=now,
            updated_at=now,
            parent_ref=parent_ref,
            overlay_ref=overlay_json,
        )
        self.store.create_thread(thread)

        uploads = (self.uploads_dir or Path.home() / ".session-trail" / "chat_uploads") / thread.id
        uploads.mkdir(parents=True, exist_ok=True)
        overlay_path = uploads / "overlay-context.md"
        overlay_path.write_text(result.markdown, encoding="utf-8")

        if self.memory_enabled:
            try:
                from .project_memory import initialize_memory, sync_native_memory

                initialize_memory(directory, "会话视图", result.markdown[:400])
                sync_native_memory(directory)
            except OSError:
                pass  # 记忆写入失败不阻断视图创建

        prompt = (
            "你接手了本项目。请先阅读附件 overlay-context.md（会话视图）：其中是其他"
            "助手此前在本项目的历史对话，把它们当作自己的工作经历来理解。然后检查"
            "工作区当前状态，继续推进。"
        )
        attachments = [
            {"kind": "upload", "name": "overlay-context.md", "path": str(overlay_path), "mime": "text/markdown"},
        ]
        self.store.append_chat_message(thread.id, "user", prompt, utc_now(), attachments=attachments)
        return {
            "thread": thread,
            "stats": {**result.stats, "layers_meta": layers},
            "overlay_path": str(overlay_path),
        }

    def refresh_overlay(self, thread_id: str) -> dict:
        """重新物化视图底层（源会话可能已增长）；返回统计。"""
        from .handoff import build_overlay

        thread = self.store.get_thread(thread_id)
        if thread is None or not thread.overlay_ref:
            raise ChatError("overlay not found")
        try:
            ref = json.loads(thread.overlay_ref)
        except json.JSONDecodeError:
            raise ChatError("overlay ref corrupted")
        layers = [item for item in (ref.get("layers") or []) if item.get("kind") in ("session", "thread")]
        if not layers:
            raise ChatError("overlay has no layers")
        result = build_overlay(self.store, self.adapters, layers, thread.workdir, thread.source)
        uploads = (self.uploads_dir or Path.home() / ".session-trail" / "chat_uploads") / thread_id
        uploads.mkdir(parents=True, exist_ok=True)
        (uploads / "overlay-context.md").write_text(result.markdown, encoding="utf-8")
        self.store.set_thread_overlay(thread_id, json.dumps(
            {"layers": layers, "materialized_at": result.stats.get("as_of")},
            ensure_ascii=False,
        ))
        return {"stats": result.stats}

    def _try_polish(self, source: str, session, fallback_brief: str) -> str | None:
        """让源 agent 自己为交接写一段状态总结（60s 超时；失败返回 None）。

        仅对支持 one-shot `-p` 的来源可用（kimi/claude/codebuddy 系）。
        """
        import subprocess

        from .adapters.chat_parsers import CHAT_BACKENDS

        backend = CHAT_BACKENDS.get(source)
        if backend is None or backend.prompt_via != "argv" or session is None:
            return None
        executable = backend.resolve_executable()
        if executable is None:
            return None
        prompt = (
            "你即将把当前任务交接给另一个 agent 继续。请基于我们这次会话的内容，"
            "写一份 200-400 字的交接状态简报，包含：任务目标、已完成的关键步骤、"
            "当前进行到哪、下一步建议。只输出简报本身，不要寒暄。"
        )
        argv = backend.build_argv(None)
        argv.append(prompt)
        if not shutil.which(argv[0]):
            argv[0] = executable
        try:
            result = subprocess.run(
                argv,
                cwd=session.workdir if Path(session.workdir).is_dir() else None,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=60,
                start_new_session=True,
                env=_user_env(),
            )
        except (OSError, subprocess.TimeoutExpired):
            return None
        if result.returncode != 0:
            return None
        output = (result.stdout or "").strip()
        if not output or len(output) < 40:
            return None
        # 解析输出里的纯文本回复（stream-json 行或纯文本都容忍）
        import json as _json

        parts: list[str] = []
        for line in output.splitlines():
            line = line.strip()
            if not line.startswith("{"):
                parts.append(line)
                continue
            try:
                payload = _json.loads(line)
            except (json.JSONDecodeError, UnicodeDecodeError):
                continue
            if payload.get("role") == "assistant":
                content = payload.get("content")
                if isinstance(content, str):
                    parts.append(content)
                elif isinstance(content, list):
                    parts.extend(
                        str(block.get("text"))
                        for block in content
                        if isinstance(block, dict) and block.get("text")
                    )
        text = "\n".join(p for p in parts if p).strip()
        return text or None

    def set_thread_agent(self, thread_id: str, new_source: str) -> ChatThread:
        """把现有线程切换到另一个 agent 继续对话（额度用完/换工具场景）。

        历史消息保留并自动物化为只读附件（自层注入），新 agent 首回合
        即获得全部此前对话；ACP 会话与原生 session 引用重置（不同 agent
        的会话存储互不相通），source 持久化为新 agent。
        """
        from .quota import prefer_not_limited

        thread = self.store.get_thread(thread_id)
        if thread is None:
            raise ChatError("thread not found")
        backend = CHAT_BACKENDS.get(new_source)
        if backend is None:
            raise ChatError("chat unsupported for target source")
        if backend.resolve_executable() is None:
            raise ChatError(f"{backend.executable} not found")
        if new_source == thread.source:
            return thread  # 重复切换同一 agent：无操作（避免堆叠接手提示）
        if self.data_dir:
            fallback = prefer_not_limited([new_source], self.data_dir)
            if fallback is None:
                raise ChatError(f"{new_source} is currently rate-limited")
        self.store.set_thread_source(thread_id, new_source)
        # 唤醒旧线程挂起审批并关闭旧 ACP 会话（不再需要）
        self._cancel_thread_approvals(thread_id)
        with self._acp_lock:
            old_client = self._acp_clients.pop(thread_id, None)
            self._needs_history_recovery.discard(thread_id)
        if old_client is not None:
            old_client[0].close()
        self.store.set_thread_acp_session(thread_id, None)
        self.store.set_thread_session_ref(thread_id, None)
        # 保留 config 中与 agent 无关的部分；清空 model（各家模型名不同）
        self.store.set_thread_settings(thread_id, {"model": "", "thinking": "", "mode": ""})
        # 会话视图自层注入：线程历史从不发给模型，新 agent 的原生会话也没
        # 有任何本线程上下文——把已有对话物化为只读附件，下一回合自动并入
        # （start_turn 的种子并入会带上最后一条注入消息的附件）。
        history = [
            {"role": m.role, "text": m.text, "timestamp": m.created_at}
            for m in self.store.thread_messages(thread_id)
        ]
        if history:
            try:
                from .handoff import _format_transcript

                uploads = (self.uploads_dir or Path.home() / ".session-trail" / "chat_uploads") / thread_id
                uploads.mkdir(parents=True, exist_ok=True)
                path = uploads / "thread-history.md"
                path.write_text(_format_transcript(history), encoding="utf-8")
                note = (
                    f"你刚接手本线程（此前由 {thread.source} 处理）。请先阅读附件 "
                    "thread-history.md 了解此前对话，再继续。"
                )
                self.store.append_chat_message(
                    thread_id, "user", note, utc_now(),
                    attachments=[{
                        "kind": "upload", "name": "thread-history.md",
                        "path": str(path), "mime": "text/markdown",
                    }],
                )
            except OSError:
                pass  # 物化失败不阻断切换
        updated = self.store.get_thread(thread_id)
        return updated

    def delete_messages_from(self, thread_id: str, message_id: int) -> int:
        """删除一条消息及其后全部消息；并重置会话引用——ACP 原生会话里
        仍记着被删内容，下回合须新开会话并从当前残留历史重建上下文。"""
        thread = self.store.get_thread(thread_id)
        if thread is None:
            raise ChatError("thread not found")
        deleted = self.store.delete_messages_from(thread_id, message_id, utc_now())
        if deleted == 0:
            raise ChatError("message not found")
        self._cancel_thread_approvals(thread_id)
        with self._acp_lock:
            client = self._acp_clients.pop(thread_id, None)
            if self.store.thread_messages(thread_id):
                self._needs_history_recovery.add(thread_id)
            else:
                self._needs_history_recovery.discard(thread_id)
        if client is not None:
            client[0].close()
        self.store.set_thread_acp_session(thread_id, None)
        self.store.set_thread_session_ref(thread_id, None)
        return deleted

    def set_thread_settings(self, thread_id: str, values: dict[str, str]) -> None:
        thread = self.store.get_thread(thread_id)
        if thread is None:
            raise ChatError("thread not found")
        self.store.set_thread_settings(thread_id, values)
        client = self._acp_client(thread_id)
        if client is None:
            return  # 下一次回合开始前由 _AcpTurn 应用
        updated = self.store.get_thread(thread_id)
        if updated is None:
            return
        for config_id, value in (updated.config or {}).items():
            if value and client.current_config(config_id) != value:
                try:
                    client.set_config(config_id, value)
                except AcpError:
                    pass  # 选择器数据可能含 agent 不支持的值；下回合再报
        self._touch_acp(thread_id)

    def start_turn(self, thread_id: str, prompt: str, attachments: list[dict] | None = None) -> str:
        thread = self.store.get_thread(thread_id)
        if thread is None:
            raise ChatError("thread not found")
        backend = CHAT_BACKENDS.get(thread.source)
        if backend is None:
            raise ChatError("chat unsupported for source")
        executable = backend.resolve_executable()
        if executable is None:
            raise ChatError(f"{backend.executable} not found")
        prompt = prompt.strip()
        if not prompt and not attachments:
            raise ChatError("empty prompt")
        max_chars = self._max_prompt_chars(thread.source)
        if len(prompt) > max_chars:
            raise ChatError(f"prompt exceeds {max_chars} characters")
        # 附件统一为路径引用：kind=path（零拷贝）与 kind=upload（已由
        # server 落盘）在 agent 视角等价——都是本机可读的文件路径。
        user_attachments: list[dict] = []
        for att in attachments or []:
            path_value = att.get("path")
            if not isinstance(path_value, str) or not path_value:
                raise ChatError("invalid attachment path")
            path_obj = Path(path_value).expanduser()
            if not path_obj.is_file():
                raise ChatError(f"attachment missing: {path_obj.name}")
            user_attachments.append({
                "kind": att.get("kind") or "upload",
                "name": str(att.get("name") or path_obj.name)[:200],
                "path": str(path_obj),
                "mime": str(att.get("mime") or ""),
            })
        if len(user_attachments) > MAX_USER_ATTACHMENTS:
            raise ChatError("too many attachments")

        # 并发限流 + 同线程防重入 + 清理已过期任务（在写库前原子占位）
        with self._lock:
            self._prune_locked()
            active_turns = [t for t in self._turns.values() if t.finished_at is None]
            if thread_id in self._starting_threads or any(t.thread_id == thread_id for t in active_turns):
                raise ChatError("thread already running")
            if len(active_turns) + len(self._starting_threads) >= MAX_CONCURRENT_TASKS:
                raise ChatError("too many running chats")
            self._starting_threads.add(thread_id)

        try:
            # 区分「用户本轮附件」与「系统上下文种子附件」：
            # - chat_messages 只保存用户本轮自己的附件，彻底避免旧附件滚雪球；
            # - 仅当底层尚无已建立会话（首次启动 / 交接首轮 / 视图首轮 / 换 Agent 首轮）
            #   时，把系统种子附件（handoff.md / transcript.md / overlay-context.md /
            #   thread-history.md）并入发给 Agent 的 prompt_attachments。
            prompt_attachments: list[dict] = list(user_attachments)
            handoff_notes: list[str] = []
            if not thread.acp_session_id and not thread.session_ref:
                existing = self.store.thread_messages(thread_id)
                seed_msgs = [
                    m for m in existing
                    if m.role == "user" and any(a.get("name") in SYSTEM_SEED_NAMES for a in (m.attachments or []))
                ]
                # 交接提示语（“你刚接手本线程…请先阅读附件 thread-history.md…”）
                # 此前只落库、不随回合发出：agent 实际只收到用户的下一句话
                # （如“继续”），便以为对话从零开始、也不去找历史附件——用户
                # 实测复现过换 Agent 后失忆。这里把全部提示语并入本回合 prompt。
                for seed in seed_msgs:
                    if HANDOFF_NOTE_MARK in seed.text and seed.text not in handoff_notes:
                        handoff_notes.append(seed.text)
                picked_seeds = []
                if seed_msgs:
                    picked_seeds.append(seed_msgs[0])
                    if seed_msgs[-1] is not seed_msgs[0]:
                        picked_seeds.append(seed_msgs[-1])
                for seed in picked_seeds:
                    for att in seed.attachments:
                        if att.get("name") not in SYSTEM_SEED_NAMES:
                            continue
                        if att.get("path") and Path(att["path"]).is_file():
                            if not any(item["path"] == att["path"] for item in prompt_attachments):
                                prompt_attachments.append({
                                    "kind": att.get("kind") or "upload",
                                    "name": str(att.get("name") or "")[:200],
                                    "path": att["path"],
                                    "mime": str(att.get("mime") or ""),
                                })
            self.store.append_chat_message(
                thread_id, "user", prompt, utc_now(), attachments=user_attachments or None
            )
            # 长会话治理：自上次 [compaction-point] 以来每累积满阈值条非系统消息记一次 marker
            all_msgs = self.store.thread_messages(thread_id)
            since_marker = 0
            for msg in reversed(all_msgs):
                if msg.role == "system" and msg.text.startswith("[compaction-point]"):
                    break
                if msg.role != "system":
                    since_marker += 1
            if since_marker >= HISTORY_COMPACTION_THRESHOLD:
                self.store.append_chat_message(
                    thread_id, "system",
                    f"[compaction-point] 历史已达 {len(all_msgs)} 条（阈值 {HISTORY_COMPACTION_THRESHOLD}）",
                    utc_now(),
                )
            if thread.title in ("", "New chat", "新对话"):
                # 首条消息自动命名线程（AionUI 式体验）。
                title = prompt.replace("\n", " ")[:TITLE_MAX_CHARS].strip() or "New chat"
                self.store.rename_thread(thread.id, title, utc_now())
            # 提示语只增补发往 agent 的 prompt，落库仍是用户原话。
            agent_prompt = "\n".join(handoff_notes) + f"\n\n{prompt}" if handoff_notes else prompt
            if backend.acp_command is not None or backend.acp_command_builder is not None:
                acp_command = backend.resolve_acp_command()
                if acp_command is not None:
                    turn: _TurnBase = _AcpTurn(
                        manager=self, thread=thread, prompt=agent_prompt, backend=backend,
                        acp_command=acp_command, attachments=prompt_attachments,
                    )
                else:
                    # ACP 依赖（如 npx 适配器）不可用：回退 one-shot。
                    turn = _ChatTask(
                        manager=self, thread=thread, prompt=agent_prompt, backend=backend,
                        executable=executable, attachments=prompt_attachments,
                    )
            else:
                turn = _ChatTask(
                    manager=self, thread=thread, prompt=agent_prompt, backend=backend,
                    executable=executable, attachments=prompt_attachments,
                )
            with self._lock:
                self._turns[turn.task_id] = turn
                self._starting_threads.discard(thread_id)
        except Exception:
            with self._lock:
                self._starting_threads.discard(thread_id)
            raise
        turn.start()
        return turn.task_id

    def subscribe(self, task_id: str) -> "_TurnBase | None":
        with self._lock:
            turn = self._turns.get(task_id)
        return turn

    def cancel(self, task_id: str) -> bool:
        with self._lock:
            turn = self._turns.get(task_id)
        if turn is None or turn.is_finished:
            return False
        turn.request_cancel()
        return True

    def pending_approvals(self, thread_id: str) -> list[dict]:
        return self.store.list_pending_approvals(thread_id)

    def decide_approval(self, approval_id: str, option_id: str | None) -> bool:
        with self._acp_lock:
            entry = self._approvals.get(approval_id)
        if entry is None:
            return False
        _tid, decided, decision = entry
        decision["option_id"] = option_id
        decided.set()
        return True

    def _cancel_thread_approvals(self, thread_id: str | None = None) -> None:
        """唤醒并取消指定线程（或全部线程）挂起的审批，避免取消回合/关闭时干卡到超时。"""
        with self._acp_lock:
            targets = [
                (decided, decision)
                for tid, decided, decision in self._approvals.values()
                if thread_id is None or tid == thread_id
            ]
        for decided, decision in targets:
            decision["option_id"] = None
            decided.set()

    def _thread_init_lock(self, thread_id: str) -> threading.Lock:
        with self._acp_lock:
            lock = self._thread_init_locks.get(thread_id)
            if lock is None:
                lock = threading.Lock()
                self._thread_init_locks[thread_id] = lock
            return lock

    def _consume_history_recovery(self, thread_id: str) -> bool:
        with self._acp_lock:
            if thread_id in self._needs_history_recovery:
                self._needs_history_recovery.discard(thread_id)
                return True
            return False

    def _has_prior_conversation(self, thread_id: str, *, exclude_last: bool = False) -> bool:
        """判断线程在当前消息之前是否已有真实历史对话（非纯初始种子消息）。"""
        messages = self.store.thread_messages(thread_id)
        if exclude_last and messages:
            messages = messages[:-1]
        for msg in messages:
            if msg.role == "assistant" and (msg.text or "").strip():
                return True
            if msg.role == "user" and (msg.text or "").strip():
                atts = msg.attachments or []
                is_pure_seed = bool(atts) and all(a.get("name") in SYSTEM_SEED_NAMES for a in atts)
                if not is_pure_seed:
                    return True
        return False

    def _max_prompt_chars(self, source: str) -> int:
        adapter = next((item for item in self.adapters if item.source == source), None)
        support = adapter.chat_support() if adapter is not None else None
        return support.max_prompt_chars if support is not None else DEFAULT_MAX_PROMPT_CHARS

    def _prune_locked(self) -> None:
        """回收过期任务，避免注册表无限增长。"""
        now = time.monotonic()
        expired = [
            task_id
            for task_id, turn in self._turns.items()
            if turn.finished_at is not None and now - turn.finished_at > TASK_RETENTION_SECONDS
        ]
        for task_id in expired:
            del self._turns[task_id]
        while len(self._turns) > TASK_RETENTION_MAX:
            finished = sorted(
                (item for item in self._turns.items() if item[1].finished_at is not None),
                key=lambda item: item[1].finished_at,
            )
            if not finished:
                break
            del self._turns[finished[0][0]]

    # ---- ACP 会话生命周期 ----

    def _acp_client(self, thread_id: str) -> AcpClient | None:
        with self._acp_lock:
            entry = self._acp_clients.get(thread_id)
        if entry is None:
            return None
        client, _last_used = entry
        return client if client.alive else None

    def _ensure_acp_client(self, thread: ChatThread, acp_command: tuple[str, ...]) -> AcpClient:
        """复用或新建线程的 ACP 会话；按 thread_id 加细粒度初始化锁，避免并发双起进程。

        优先：新线程复用预建会话（工作目录一致时）→ 恢复历史会话 → 新建。
        """
        existing = self._acp_client(thread.id)
        if existing is not None:
            return existing
        with self._thread_init_lock(thread.id):
            existing = self._acp_client(thread.id)
            if existing is not None:
                return existing
            # 重新读一次最新线程元数据（可能被并发完成的初始化更新了 acp_session_id）
            latest = self.store.get_thread(thread.id)
            if latest is not None:
                thread = latest
            # 仅当线程尚无 acp_session_id（全新线程）时才复用起始页预建的空白会话，
            # 避免空白预建会话劫持已有旧线程、跳过 load_session 造成失忆。
            if not thread.acp_session_id:
                with self._acp_lock:
                    pending = self._pending_sessions.pop(thread.source, None)
                if pending is not None and pending[0].alive and pending[0].session_id:
                    client = pending[0]
                    if Path(client.cwd).resolve() == Path(thread.workdir).resolve():
                        self._bind_client(thread, client)
                        return client
                    client.close()  # 工作目录不同：预建会话作废，按线程目录重建
            resolved_command = list(acp_command)
            if not shutil.which(resolved_command[0]):
                backend = CHAT_BACKENDS.get(thread.source)
                resolved = backend.resolve_executable() if backend else None
                if resolved:
                    resolved_command[0] = resolved
            # 握手与 session/load 期间不挂真实 on_update/on_permission 回调：
            # 按 ACP 规范，session/load 返回前会全量回放历史 session/update 通知，
            # 若此时已挂真实回调会把旧会话历史污染进新一轮回复与 blocks_json。
            # 等 load_session()/new_session() 完成后再由 _bind_client() 挂上真实回调。
            client = AcpClient(
                command=resolved_command,
                env=self._acp_env(CHAT_BACKENDS.get(thread.source)),
                cwd=thread.workdir,
                on_update=lambda _update: None,
                on_permission=lambda _params: {"outcome": {"outcome": "cancelled"}},
                on_closed=lambda thread_id=thread.id: self._drop_acp_client(thread_id),
            )
            client.start()
            resumed = False
            had_prev_session = bool(thread.acp_session_id)
            if thread.acp_session_id:
                try:
                    client.load_session(thread.acp_session_id, thread.workdir)
                    resumed = True
                except AcpError:
                    resumed = False  # 会话失效则新开
            if not resumed:
                client.new_session(thread.workdir)
                if had_prev_session:
                    # 即使本次 _ensure_acp_client 由 thread_config() 提前触发，
                    # 也能在后续第一轮 _AcpTurn 时感知到“刚从失联旧会话回退到新会话”。
                    client.resumed_fallback = True
            self._bind_client(thread, client)
            return client

    def _bind_client(self, thread: ChatThread, client: AcpClient) -> None:
        """把会话绑定到线程：重写回调路由 + 持久化 session 引用。"""
        client.on_update = lambda update, thread_id=thread.id: self._handle_acp_update(thread_id, update)
        client.on_permission = lambda params, thread_id=thread.id: self._handle_acp_permission(thread_id, params)
        client.on_closed = lambda thread_id=thread.id: self._drop_acp_client(thread_id)
        if client.session_id:
            self.store.set_thread_acp_session(thread.id, client.session_id)
        if client.config_options:
            self._config_cache[thread.source] = client.config_options
            self._save_config_cache()
        with self._acp_lock:
            self._acp_clients[thread.id] = (client, time.monotonic())

    def _touch_acp(self, thread_id: str) -> None:
        with self._acp_lock:
            entry = self._acp_clients.get(thread_id)
            if entry is not None:
                self._acp_clients[thread_id] = (entry[0], time.monotonic())

    def _drop_acp_client(self, thread_id: str) -> None:
        with self._acp_lock:
            self._acp_clients.pop(thread_id, None)

    def _materialize_thread_history(self, thread_id: str, *, exclude_last: bool = False) -> dict | None:
        """把线程已有对话物化为 thread-history.md 附件，供换 Agent 或会话失效重建时恢复上下文。"""
        messages = self.store.thread_messages(thread_id)
        if exclude_last and messages:
            messages = messages[:-1]
        history = [
            {"role": m.role, "text": m.text, "timestamp": m.created_at}
            for m in messages
            if (m.text or "").strip()
        ]
        if not history:
            return None
        try:
            from .handoff import _format_transcript

            uploads = (self.uploads_dir or Path.home() / ".session-trail" / "chat_uploads") / thread_id
            uploads.mkdir(parents=True, exist_ok=True)
            path = uploads / "thread-history.md"
            path.write_text(_format_transcript(history), encoding="utf-8")
            return {
                "kind": "upload",
                "name": "thread-history.md",
                "path": str(path),
                "mime": "text/markdown",
            }
        except OSError:
            return None

    def _reap_idle_clients(self, now: float | None = None) -> list[str]:
        """关闭空闲超时的 ACP 子进程；绝不回收仍有进行中回合的线程。"""
        current = time.monotonic() if now is None else now
        with self._lock:
            busy_threads = {
                turn.thread_id
                for turn in self._turns.values()
                if turn.finished_at is None and turn.thread_id
            }
        with self._acp_lock:
            expired = [
                thread_id
                for thread_id, (client, last_used) in self._acp_clients.items()
                if thread_id not in busy_threads and current - last_used > ACP_IDLE_SECONDS
            ]
            pending_expired = [
                source
                for source, (client, last_used) in self._pending_sessions.items()
                if current - last_used > ACP_IDLE_SECONDS
            ]
        for thread_id in expired:
            with self._acp_lock:
                entry = self._acp_clients.pop(thread_id, None)
            if entry is not None:
                entry[0].close()
        for source in pending_expired:
            with self._acp_lock:
                entry = self._pending_sessions.pop(source, None)
            if entry is not None:
                entry[0].close()
        return expired

    def _reap_loop(self) -> None:
        while True:
            time.sleep(ACP_REAP_INTERVAL)
            self._reap_idle_clients()

    def close_all(self) -> None:
        self._cancel_thread_approvals(None)
        with self._acp_lock:
            clients = [client for client, _last in self._acp_clients.values()]
            clients.extend(client for client, _last in self._pending_sessions.values())
            self._acp_clients.clear()
            self._pending_sessions.clear()
        for client in clients:
            client.close()

    # ---- ACP 更新 / 审批 ----

    def _active_turn_for(self, thread_id: str) -> _TurnBase | None:
        with self._lock:
            for turn in self._turns.values():
                if turn.thread_id == thread_id and turn.finished_at is None:
                    return turn
        return None

    def _handle_acp_update(self, thread_id: str, update: dict) -> None:
        self._touch_acp(thread_id)
        turn = self._active_turn_for(thread_id)
        if turn is None:
            return
        kind = update.get("sessionUpdate")
        if kind == "agent_message_chunk":
            text = str((update.get("content") or {}).get("text") or "")
            if text:
                turn.assistant_text.append(text)
                turn._emit({"type": "text", "text": text, "delta": True})
        elif kind == "agent_thought_chunk":
            text = str((update.get("content") or {}).get("text") or "")
            if text:
                turn._emit({"type": "thought", "text": text, "delta": True})
        elif kind in ("tool_call", "tool_call_update"):
            turn._emit({
                "type": "tool",
                "tool": {
                    "toolCallId": update.get("toolCallId"),
                    "title": update.get("title"),
                    "kind": update.get("kind"),
                    "status": update.get("status"),
                },
            })
        elif kind == "session_info_update":
            title = update.get("title")
            if title:
                self.store.rename_thread(thread_id, str(title)[:TITLE_MAX_CHARS], utc_now())
                turn._emit({"type": "title", "text": str(title)})

    def _handle_acp_permission(self, thread_id: str, params: dict) -> dict:
        """ACP 权限请求：登记待审批项并阻塞等待 UI 决策。"""
        self._touch_acp(thread_id)
        options = params.get("options") or []
        tool_call = params.get("toolCall") or {}
        approval_id = uuid.uuid4().hex
        decided = threading.Event()
        decision: dict = {"option_id": None}
        self.store.create_approval(
            approval_id=approval_id,
            thread_id=thread_id,
            title=str(tool_call.get("title") or params.get("kind") or "tool"),
            kind=str(tool_call.get("kind") or ""),
            options_json=json.dumps(options, ensure_ascii=False),
        )
        with self._acp_lock:
            self._approvals[approval_id] = (thread_id, decided, decision)
        try:
            if not decided.wait(APPROVAL_TIMEOUT_SECONDS):
                option_id = None  # 超时按取消处理
            else:
                option_id = decision["option_id"]
        finally:
            with self._acp_lock:
                self._approvals.pop(approval_id, None)
            self.store.resolve_approval(approval_id, option_id, timeout=option_id is None)
            self._touch_acp(thread_id)
        if option_id is None:
            return {"outcome": {"outcome": "cancelled"}}
        return {"outcome": {"outcome": "selected", "optionId": option_id}}


class _AcpTurn(_TurnBase, threading.Thread):
    """ACP 回合：复用线程的长驻会话，prompt 阻塞至 stopReason。"""

    def __init__(
        self,
        manager: ChatManager,
        thread: ChatThread,
        prompt: str,
        backend: ChatBackend,
        acp_command: tuple[str, ...],
        attachments: list[dict] | None = None,
    ) -> None:
        threading.Thread.__init__(self, name="session-trail-acp", daemon=True)
        _TurnBase.__init__(self)
        self.manager = manager
        self.thread_id = thread.id
        self.thread = thread
        self.prompt = prompt
        self.backend = backend
        self.acp_command = acp_command
        self.attachments = list(attachments or [])
        self.content_blocks = _content_blocks(prompt, self.attachments)

    def request_cancel(self) -> None:
        self._cancel.set()
        self.manager._cancel_thread_approvals(self.thread.id)
        client = self.manager._acp_client(self.thread.id)
        if client is not None:
            client.cancel()

    def run(self) -> None:
        try:
            self._run_turn()
        finally:
            self.finish()

    def _run_turn(self) -> None:
        self.thread_id = self.thread.id
        try:
            client = self.manager._ensure_acp_client(self.thread, self.acp_command)
        except AcpError as error:
            self._emit({"type": "error", "text": str(error)})
            return
        self.manager._touch_acp(self.thread.id)

        def _apply_config(target: AcpClient) -> None:
            # 应用线程设置（通用键值：模型/思考强度/模式及各 agent 自有配
            # 置），失败继续用会话当前值。
            for config_id, value in (self.thread.config or {}).items():
                if value and target.current_config(config_id) != value:
                    try:
                        target.set_config(config_id, value)
                    except AcpError as error:
                        self._emit({"type": "error", "text": str(error)})

        _apply_config(client)
        resumed_ref = self.thread.acp_session_id

        def _blocks_with_recovery() -> list[dict]:
            """原生会话真失效而新开空白会话时，把本线程已有对话作为 thread-history.md 注入。"""
            hist_att = self.manager._materialize_thread_history(self.thread.id, exclude_last=True)
            if hist_att is None:
                return self.content_blocks
            atts = list(self.attachments)
            if not any(item.get("path") == hist_att["path"] for item in atts):
                atts.append(hist_att)
            recovered_prompt = (
                "（系统提示：原底层会话已断开并新建会话。请先阅读附件 thread-history.md "
                "了解此前已进行的对话进展，再回答用户下面这条追问，不要从头重复已完成的工作。）\n\n"
                f"{self.prompt}"
            )
            return _content_blocks(recovered_prompt, atts)

        already_has_history_seed = any(
            item.get("name") == "thread-history.md" for item in self.attachments
        )
        rollback_recovery = self.manager._consume_history_recovery(self.thread.id)
        need_recovery = bool(
            client.resumed_fallback
            or rollback_recovery
            or (resumed_ref and client.session_id and client.session_id != resumed_ref)
            or (
                not resumed_ref
                and not already_has_history_seed
                and self.manager._has_prior_conversation(self.thread.id, exclude_last=True)
            )
        )
        if client.resumed_fallback:
            client.resumed_fallback = False
        send_blocks = _blocks_with_recovery() if need_recovery else self.content_blocks
        try:
            stop_reason = client.prompt_blocks(send_blocks)
        except AcpError as error:
            # 会话引用失效（agent 升级清空会话存储、会话过期等）时可能 load 后
            # 在 prompt 才报错：丢引用新开会话重试一次，并注入本线程已有历史。
            if not resumed_ref or self._cancel.is_set():
                self._emit({"type": "error", "text": str(error)})
                return
            self.manager.store.set_thread_acp_session(self.thread.id, "")
            client.close()
            self.manager._drop_acp_client(self.thread.id)
            fresh = self.manager.store.get_thread(self.thread.id)
            if fresh is None:
                self._emit({"type": "error", "text": str(error)})
                return
            self.thread = fresh
            # 清空失败前已吐出的半截缓冲，避免与重试后的新回复拼在一起落库。
            self.assistant_text.clear()
            self.thought_text.clear()
            self.blocks.clear()
            try:
                client = self.manager._ensure_acp_client(self.thread, self.acp_command)
                client.resumed_fallback = False
                self.manager._touch_acp(self.thread.id)
                _apply_config(client)
                stop_reason = client.prompt_blocks(_blocks_with_recovery())
            except AcpError as retry_error:
                self._emit({"type": "error", "text": str(retry_error)})
                return
        text = "".join(self.assistant_text)
        thinking = "".join(self.thought_text)
        if text.strip() or thinking.strip() or self.blocks:
            self.manager.store.append_chat_message(
                self.thread.id, "assistant", text, utc_now(),
                thinking=thinking, blocks=self.blocks or None,
            )
        if client.session_id and client.session_id != self.thread.acp_session_id:
            self.manager.store.set_thread_acp_session(self.thread.id, client.session_id)
        self.manager._touch_acp(self.thread.id)
        self._emit({"type": "done", "text": stop_reason})


class _ChatTask(_TurnBase, threading.Thread):
    """one-shot 回合 = 一个 Agent 子进程 + 一段可重放的事件历史。

    事件追加进 self.events 并以 Condition 通知订阅者；SSE 处理器按
    游标重放，不消费元素，因此多客户端/断线重连都安全。
    """

    def __init__(
        self,
        manager: ChatManager,
        thread: ChatThread,
        prompt: str,
        backend: ChatBackend,
        executable: str,
        attachments: list[dict] | None = None,
    ) -> None:
        threading.Thread.__init__(self, name="session-trail-chat", daemon=True)
        _TurnBase.__init__(self)
        self.manager = manager
        self.thread_id = thread.id
        self.thread = thread
        self.prompt = prompt
        self.backend = backend
        self.executable = executable
        self.attachments = attachments or []
        self._process: subprocess.Popen | None = None

    @property
    def alive(self) -> bool:
        return self._process is not None and self._process.poll() is None

    def request_cancel(self) -> None:
        self._cancel.set()
        self._terminate()

    def _terminate(self) -> None:
        """终止整个进程组：Agent CLI 会派生工具子进程，只杀主进程的话
        孙进程仍握着 stdout 管道，取消会迟迟不生效。"""
        process = self._process
        if process is None or process.poll() is not None:
            return
        try:
            if os.name == "posix" and process.pid:
                os.killpg(os.getpgid(process.pid), signal.SIGTERM)
            else:
                process.terminate()
            process.wait(timeout=CANCEL_GRACE_SECONDS)
        except (OSError, subprocess.TimeoutExpired):
            try:
                if os.name == "posix" and process.pid:
                    os.killpg(os.getpgid(process.pid), signal.SIGKILL)
                else:
                    process.kill()
            except OSError:
                pass

    def run(self) -> None:
        try:
            self._run_process()
        finally:
            self.finish()

    def _run_process(self) -> None:
        prompt = self.prompt
        attachments = list(self.attachments)
        already_has_history_seed = any(
            item.get("name") == "thread-history.md" for item in attachments
        )
        rollback_recovery = self.manager._consume_history_recovery(self.thread.id)
        if not self.thread.session_ref and (
            rollback_recovery
            or (
                not already_has_history_seed
                and self.manager._has_prior_conversation(self.thread.id, exclude_last=True)
            )
        ):
            hist_att = self.manager._materialize_thread_history(self.thread.id, exclude_last=True)
            if hist_att is not None:
                if not any(item.get("path") == hist_att["path"] for item in attachments):
                    attachments.append(hist_att)
                prompt = (
                    "（系统提示：会话上下文已按当前残留记录重建。请先阅读附件 thread-history.md "
                    "了解此前对话，再回答下面这条消息。）\n\n"
                    f"{prompt}"
                )
        if attachments:
            # one-shot 通道没有 resource_link：把附件路径写进提示词，
            # 由 agent 的读取工具自行打开（零拷贝）。
            lines = "\n".join(f"- {att['path']}" for att in attachments)
            prompt = f"{prompt}\n\n[附件文件]\n{lines}"
        argv = self.backend.build_argv(self.thread.session_ref)
        if self.backend.prompt_via == "argv":
            argv.append(prompt)
        if self.executable and not shutil.which(self.backend.executable):
            # PATH 里没有该 CLI（托盘场景）：用候选目录探测到的绝对路径启动。
            argv[0] = self.executable
        try:
            self._process = subprocess.Popen(
                argv,
                cwd=self.thread.workdir,
                stdin=subprocess.PIPE if self.backend.prompt_via == "stdin" else subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                encoding="utf-8",
                errors="replace",
                start_new_session=True,  # POSIX：独立进程组便于整组终止；Windows 忽略
                env=_user_env(),
            )
        except OSError as error:
            self._persist_assistant(f"failed to start {self.backend.executable}: {error}")
            self._emit({"type": "error", "text": f"failed to start agent: {error}"})
            return
        if self.backend.prompt_via == "stdin" and self._process.stdin is not None:
            # 大 prompt 可能超过管道缓冲，另起线程写入避免与 stdout 读取互锁。
            feeder = threading.Thread(target=lambda: self._feed_stdin(prompt), daemon=True)
            feeder.start()
        parse_line = self.backend.create_parser()
        deadline = datetime.now(timezone.utc).timestamp() + TASK_TIMEOUT_SECONDS
        assistant_parts: list[str] = []
        error_text: str | None = None
        session_ref = self.thread.session_ref
        timed_out = False
        assert self._process.stdout is not None
        for line in self._process.stdout:
            if self._cancel.is_set():
                break
            if datetime.now(timezone.utc).timestamp() > deadline:
                timed_out = True
                self.request_cancel()
                break
            event = parse_line(line.rstrip("\r\n"))
            if event is None:
                continue
            if event.session_ref and event.session_ref != session_ref:
                session_ref = event.session_ref
                self.manager.store.set_thread_session_ref(self.thread.id, session_ref)
            if event.type == "segment_end":
                # 一条消息结束（claude partial 边界）：下一段增量开新段。
                if assistant_parts and assistant_parts[-1]:
                    assistant_parts.append("")
                continue
            if event.type == "text" and event.text:
                if event.replace:
                    # 累积型事件（如 codex item.updated）：整段替换当前
                    # 助手文本，不再追加。
                    assistant_parts = [event.text]
                elif event.delta and assistant_parts:
                    # 同一条消息的增量分片：直接续写，不加段落分隔。
                    assistant_parts[-1] += event.text
                else:
                    assistant_parts.append(event.text)
                self._emit({
                    "type": "text",
                    "text": event.text,
                    "replace": event.replace,
                    "delta": event.delta,
                })
            elif event.type == "error":
                error_text = event.text
                self._emit({"type": "error", "text": event.text})
        # 额度事件落盘（隔离原则：只进 quota store，不进任何上下文）
        rate_event = getattr(parse_line, "rate_limit_event", None)
        if rate_event and self.manager.data_dir:
            try:
                from .quota import note_rate_limit_event

                note_rate_limit_event(self.manager.data_dir, self.thread.source, rate_event)
            except Exception:
                pass
        if self._cancel.is_set():
            self._terminate()
        exit_code = self._wait_exit()
        if timed_out:
            error_text = error_text or f"chat timed out after {int(TASK_TIMEOUT_SECONDS)}s"
        if not self._cancel.is_set() and exit_code not in (0, None) and error_text is None and not assistant_parts:
            error_text = f"{self.backend.executable} exited with code {exit_code}"
        if error_text is not None and not assistant_parts:
            self._persist_assistant(error_text)
        elif assistant_parts:
            self._persist_assistant(
                "\n\n".join(part for part in assistant_parts if part),
                thinking="".join(self.thought_text),
                blocks=self.blocks or None,
            )
        self._emit({"type": "done", "session_ref": session_ref, "cancelled": self._cancel.is_set()})

    def _feed_stdin(self, prompt: str) -> None:
        assert self._process is not None and self._process.stdin is not None
        try:
            self._process.stdin.write(prompt + "\n")
            self._process.stdin.close()
        except (OSError, ValueError):
            pass

    def _wait_exit(self) -> int | None:
        process = self._process
        if process is None:
            return None
        try:
            return process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            try:
                process.kill()
                process.wait(timeout=5)
            except (OSError, subprocess.TimeoutExpired):
                pass
            return None

    def _persist_assistant(self, text: str, thinking: str = "", blocks: list[dict] | None = None) -> None:
        self.manager.store.append_chat_message(
            self.thread.id, "assistant", text, utc_now(), thinking=thinking, blocks=blocks,
        )

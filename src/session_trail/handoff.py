"""跨 Agent 会话交接：从源会话素材生成分层交接文档。

交付形态（用户确认的"分层交付"）：
- handoff.md：机械拼接简报（任务背景 / 最近对话摘录 / 待办 / 记忆与
  计划文件清单 / 交接指引）——目标 agent 先读这份快速上手
- transcript.md：全量对话记录导出——需要细节时通读，保真无损失

生成完全不走模型（额度用尽的源 agent 也能交接）：素材来自本地落盘
文件（content 缓存 / 各家事件流 / todo 表 / 项目记忆文件）。简报头部
标注素材截止时间；交接指引提醒工作区可能存在未完成修改。

待办资产按来源读取：zcode = db.sqlite todo 表；opencode =
storage/todo/<sid>.json；其余来源无持久化待办（如实省略）。
"""

from __future__ import annotations

import json
import sqlite3
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

from contextlib import closing

from .adapters.base import BaseAdapter
from .adapters.sqlite_utils import connect_readonly
from .models import ActivitySession
from .store import LocalStore

RECENT_MESSAGES = 30
MAX_MESSAGE_CHARS = 2000
# 字节预算（Orbital RECAP_CAP_BYTES 思路）：简报 60KB、全量记录 200KB。
# 溢出保第一条用户消息 + 能放下的最新消息（oldest-first 驱逐），并注明
# 全文所在位置。
MAX_BRIEF_CHARS = 60000
MAX_TRANSCRIPT_CHARS = 200000
# 目标 agent 上下文窗口的保守映射（ACP 会话未上报窗口时用；字符而非 token）
TARGET_WINDOW_CHARS: dict[str, int] = {
    "claude-code": 600000,
    "kimi-code": 760000,
}

# 项目级记忆/计划文件（agent 自会读取，交接只列清单）
MEMORY_FILES = ("CLAUDE.md", "AGENTS.md", "KIMI.md")
PLAN_GLOBS = (".zcode/plans/*.md",)


@dataclass
class HandoffResult:
    brief: str
    transcript: str
    stats: dict = field(default_factory=dict)


def _utc_now() -> str:
    return datetime.now(timezone.utc).isoformat()


def _fmt_time(value: str | None) -> str:
    if not value:
        return "未知"
    return value.replace("T", " ")[:19]


def _clip(text: str, limit: int) -> str:
    if len(text) <= limit:
        return text
    return text[:limit] + "…[截断]"


# ---- 待办资产（按来源） ----


def _todos_zcode(adapter: BaseAdapter, session: ActivitySession) -> list[dict]:
    # 待办跟随会话的 source_locator（真实数据是 CLI 库；测试 fixture 可指向
    # 独立库）。locator 不是 zcode 库或无 todo 表时诚实返回空。
    candidates = []
    if session.source_locator:
        candidates.append(session.source_locator)
    database = getattr(adapter, "cli_path", None)
    if database is not None:
        candidates.append(str(database))
    for candidate in candidates:
        path = Path(candidate)
        if not path.is_file():
            continue
        try:
            with closing(connect_readonly(path)) as connection:
                rows = connection.execute(
                    "SELECT content, status, priority FROM todo WHERE session_id=? ORDER BY position",
                    (session.session_id,),
                ).fetchall()
            return [{"content": row[0], "status": row[1], "priority": row[2]} for row in rows]
        except sqlite3.Error:
            continue
    return []


def _todos_opencode(adapter: BaseAdapter, session_id: str) -> list[dict]:
    todo_path = adapter.root / "storage" / "todo" / f"{session_id}.json"
    if not todo_path.is_file():
        return []
    try:
        data = json.loads(todo_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError, UnicodeDecodeError):
        return []
    if not isinstance(data, list):
        return []
    return [
        {"content": item.get("content"), "status": item.get("status"), "priority": item.get("priority")}
        for item in data
        if isinstance(item, dict) and item.get("content")
    ]


def _todos(source: str, adapter: BaseAdapter, session: ActivitySession) -> list[dict]:
    if source == "zcode":
        return _todos_zcode(adapter, session)
    if source == "opencode":
        return _todos_opencode(adapter, session.session_id)
    return []


# ---- 记忆与计划文件 ----


def _memory_files(workdir: str) -> list[str]:
    base = Path(workdir).expanduser()
    if not base.is_dir():
        return []
    found: list[str] = []
    # .session-trail 三件套优先（兼容旧 session-trail/ 目录，接管 agent 首读）
    from .project_memory import resolve_memory_dir

    trail_dir = resolve_memory_dir(base)
    if trail_dir.is_dir():
        for name in ("PROJECT.md", "DECISIONS.md", "TASKS.md"):
            candidate = trail_dir / name
            if candidate.is_file():
                found.append(str(candidate))
    for name in MEMORY_FILES:
        candidate = base / name
        if candidate.is_file():
            found.append(str(candidate))
    for pattern in PLAN_GLOBS:
        for path in sorted(base.glob(pattern)):
            if path.is_file():
                found.append(str(path))
    return found


# ---- 素材收集 ----


def _source_log_paths(session: ActivitySession, adapter: BaseAdapter | None) -> list[str]:
    """源会话的原生记录路径（Orbital source-logs 块的等价物）。

    只列路径不注入内容：目标 agent 需要更早细节时自行阅读。
    """
    paths: list[str] = []
    if session.source_locator:
        paths.append(session.source_locator)
        locator = Path(session.source_locator)
        # 各家原生线程目录在 locator 附近：kimi 的 wire.jsonl、opencode
        # legacy 的 message 目录、claude 的 transcript 同目录等。
        for extra in (
            locator.parent / "agents" / "main" / "wire.jsonl",
        ):
            if extra.is_file():
                paths.append(str(extra))
    if adapter is not None:
        for attr in ("cli_path", "database_path", "config_root"):
            candidate = getattr(adapter, attr, None)
            if candidate is not None:
                paths.append(f"{candidate}（{session.source} 的本地库/配置，含该会话的持久记录）")
                break
    # 去重保序
    seen: set[str] = set()
    ordered = []
    for item in paths:
        if item not in seen:
            seen.add(item)
            ordered.append(item)
    return ordered


def _thread_source_paths(store: LocalStore, thread) -> list[str]:
    store_path = getattr(store, "path", None)
    return [str(store_path)] if store_path else []


def _collect_messages(
    store: LocalStore, adapter: BaseAdapter | None, session: ActivitySession
) -> list[dict]:
    """优先 content 缓存，未缓存回退 read_messages 并写回缓存。"""
    cached = store.list_messages(session.source, session.session_id)
    if cached:
        return [{"role": m.role, "text": m.text, "timestamp": m.timestamp} for m in cached]
    if adapter is None:
        return []
    content = adapter.read_messages(session)
    if content is None:
        return []
    return [{"role": m.role, "text": m.text, "timestamp": m.timestamp} for m in content.messages]


def _format_transcript(messages: list[dict], budget: int = MAX_TRANSCRIPT_CHARS) -> str:
    """全量记录导出：预算内全部保留；溢出保第一条用户消息（任务起点）+
    最新可放下的消息（oldest-first 驱逐），并注明省略数量。"""
    rendered: list[str] = []
    total = 0
    omitted = 0
    first_user = next((m for m in messages if m["role"] == "user"), None)
    first_user_chunk = None
    if first_user is not None:
        first_user_chunk = (
            "## [用户]（任务起点）\n\n"
            + _clip(first_user["text"], MAX_MESSAGE_CHARS * 2)
            + "\n"
        )
        total += len(first_user_chunk)
    # 从最新往回装：预算减去首条预留
    fit_budget = budget - (len(first_user_chunk) if first_user_chunk else 0) - 600
    for message in reversed(messages):
        if first_user is not None and message is first_user:
            continue
        role_label = {"user": "用户", "assistant": "助手"}.get(message["role"], message["role"])
        stamp = _fmt_time(message.get("timestamp"))
        chunk = (
            f"## [{role_label}] {stamp}\n\n"
            + _clip(message["text"], MAX_MESSAGE_CHARS * 2)
            + "\n"
        )
        if total + len(chunk) > fit_budget and rendered:
            omitted += 1
            continue
        total += len(chunk)
        rendered.append(chunk)
    rendered.reverse()
    lines = ["# 会话全量记录", ""]
    if first_user_chunk is not None:
        lines.append(first_user_chunk)
        lines.append("> ⤴ 以上为任务起点的第一条用户消息")
        lines.append("")
    lines.extend(rendered)
    if omitted:
        lines.append("")
        lines.append(f"…[超出预算，省略 {omitted} 条较早消息；更早细节请按简报中的源记录路径自行阅读]")
    return "\n".join(lines)


def build_handoff(
    store: LocalStore,
    adapters: list[BaseAdapter],
    session: ActivitySession,
    target_source: str,
    thread_title: str | None = None,
) -> HandoffResult:
    """生成简报 + 全量记录（纯本地素材，零模型调用）。"""
    adapter = next((item for item in adapters if item.source == session.source), None)
    messages = _collect_messages(store, adapter, session)
    todos = _todos(session.source, adapter, session) if adapter is not None else []
    memory = _memory_files(session.workdir)
    source_paths = _source_log_paths(session, adapter)

    transcript_budget = min(MAX_TRANSCRIPT_CHARS, TARGET_WINDOW_CHARS.get(target_source, MAX_TRANSCRIPT_CHARS) // 3)
    transcript = _format_transcript(messages, budget=transcript_budget) if messages else "# 会话全量记录\n\n（该来源暂无可解析的正文记录。）\n"

    title = session.title or thread_title or "未命名任务"
    now = _utc_now()
    last_activity = _fmt_time(session.updated_at)

    brief_lines = [
        f"# 任务交接：{title}",
        "",
        f"- 来源：{session.source}（会话 {session.session_id}）",
        f"- 目标 agent：{target_source}",
        f"- 工作目录：`{session.workdir}`",
        f"- 素材截止：{_fmt_time(now)}（来源会话最后活动 {last_activity}）",
        "",
        "> 交接说明：本简报与《会话全量记录》附件均由本地代码从源 agent 的落盘记录",
        "> 机械生成，未经模型总结。工作区可能存在**未完成的修改**，建议接管后先查看",
        "> 当前文件状态再继续。记忆与计划文件请按清单自行阅读。",
        "",
        "## 最近对话（末尾部分）",
        "",
    ]
    recent = messages[-RECENT_MESSAGES:]
    if recent:
        for message in recent:
            role_label = {"user": "用户", "assistant": "助手"}.get(message["role"], message["role"])
            brief_lines.append(f"**[{role_label}]** {_clip(message['text'], MAX_MESSAGE_CHARS)}")
            brief_lines.append("")
    else:
        brief_lines.append("（该来源暂无可解析的正文记录，请直接阅读工作区与全量记录附件。）")
        brief_lines.append("")

    brief_lines.append("## 待办")
    brief_lines.append("")
    if todos:
        for todo in todos:
            brief_lines.append(
                f"- [{todo.get('status') or '?'}] {todo['content']}（优先级：{todo.get('priority') or '?'}）"
            )
    else:
        brief_lines.append("（该来源无持久化待办记录。）")
    brief_lines.append("")

    brief_lines.append("## 源记录路径（需要更早细节时自行阅读，此处不注入内容）")
    brief_lines.append("")
    if source_paths:
        for path in source_paths:
            brief_lines.append(f"- `{path}`")
    else:
        brief_lines.append("（未发现源记录文件。）")
    brief_lines.append("")

    brief_lines.append("## 记忆与计划文件（请自行阅读）")
    brief_lines.append("")
    if memory:
        for path in memory:
            brief_lines.append(f"- `{path}`")
    else:
        brief_lines.append("（工作目录下未发现 CLAUDE.md / AGENTS.md / 计划文件。）")
    brief_lines.append("")

    brief_lines.append("## 交接指引")
    brief_lines.append("")
    brief_lines.append("1. 先读本简报，再按需阅读《会话全量记录》附件获取细节。")
    brief_lines.append("2. 查看工作目录当前状态（git status / 未保存改动），确认上次进度。")
    brief_lines.append("3. 阅读上方清单中的记忆与计划文件，遵循既有约定；其中 "
                       "`.session-trail/` 目录是本项目受维护的记忆（PROJECT=当前状态、"
                       "DECISIONS=已有决定、TASKS=待办），更新状态时请同步维护它们。")
    brief_lines.append("4. 按待办清单继续推进；完成后更新待办状态。")

    brief = "\n".join(brief_lines)
    if len(brief) > MAX_BRIEF_CHARS:
        brief = brief[:MAX_BRIEF_CHARS] + "\n…[简报超长已截断，完整内容见全量记录附件]"

    stats = {
        "messages": len(messages),
        "todos": len(todos),
        "memory_files": len(memory),
        "source_paths": len(source_paths),
        "brief_chars": len(brief),
        "transcript_chars": len(transcript),
        "as_of": now,
    }
    return HandoffResult(brief=brief, transcript=transcript, stats=stats)


def build_handoff_from_thread(
    store: LocalStore,
    thread,
    target_source: str,
) -> HandoffResult:
    """从应用内聊天线程生成交接（消息在 chat_messages 表）。"""
    messages = [
        {"role": m.role, "text": m.text, "timestamp": m.created_at}
        for m in store.thread_messages(thread.id)
    ]
    memory = _memory_files(thread.workdir)
    source_paths = _thread_source_paths(store, thread)
    transcript = _format_transcript(messages) if messages else "# 会话全量记录\n\n（线程内暂无消息。）\n"
    title = thread.title or "未命名任务"
    now = _utc_now()

    brief_lines = [
        f"# 任务交接：{title}",
        "",
        f"- 来源：应用内对话线程（agent：{thread.source}）",
        f"- 目标 agent：{target_source}",
        f"- 工作目录：`{thread.workdir}`",
        f"- 素材截止：{_fmt_time(now)}",
        "",
        "> 交接说明：本简报与《会话全量记录》附件由本地代码从线程历史机械生成。",
        "> 工作区可能存在未完成的修改，建议先查看当前状态再继续。",
        "",
        "## 对话记录（全部）",
        "",
    ]
    for message in messages:
        role_label = {"user": "用户", "assistant": "助手"}.get(message["role"], message["role"])
        brief_lines.append(f"**[{role_label}]** {_clip(message['text'], MAX_MESSAGE_CHARS)}")
        brief_lines.append("")
    if not messages:
        brief_lines.append("（线程内暂无消息。）")
        brief_lines.append("")

    brief_lines.append("## 源记录路径（需要更早细节时自行阅读）")
    brief_lines.append("")
    for path_item in source_paths:
        brief_lines.append(f"- `{path_item}`（应用内聊天线程的本地库）")
    brief_lines.append("")

    brief_lines.append("## 记忆与计划文件（请自行阅读）")
    brief_lines.append("")
    if memory:
        for path in memory:
            brief_lines.append(f"- `{path}`")
    else:
        brief_lines.append("（工作目录下未发现记忆/计划文件。）")

    brief = "\n".join(brief_lines)[:MAX_BRIEF_CHARS]
    stats = {
        "messages": len(messages),
        "todos": 0,
        "memory_files": len(memory),
        "source_paths": len(source_paths),
        "brief_chars": len(brief),
        "transcript_chars": len(transcript),
        "as_of": now,
    }
    return HandoffResult(brief=brief, transcript=transcript, stats=stats)


# ---- 会话视图（overlay）：多层只读底层 → 合成上下文 ----
# overlayfs 类比：其他 agent 在本目录的历史 = 只读 lower layer；本线程自己的
# 新对话 = 可写 upper layer。物化产物是给"接手 agent"的合成上下文文档，经
# resource_link 零拷贝通道注入；对各家原生存储只读，绝不伪造写入。

OVERLAY_MAX_LAYERS = 5
OVERLAY_MAX_MESSAGES = 200


@dataclass
class OverlayResult:
    markdown: str
    stats: dict = field(default_factory=dict)


def auto_layers(store: LocalStore, target_source: str, workdir: str) -> list[dict]:
    """自动收集该目录下其他 agent 的近期会话作为底层（≤OVERLAY_MAX_LAYERS 层）。

    按来源轮转取层（组内时间倒序）：保证每个来源至少一层入选，单一活跃
    来源的会话流不会把其他来源挤掉。目标 agent 自己的原生会话不算底层——
    它能经原生 resume 拿到真上下文。
    """
    by_source: dict[str, list[dict]] = {}
    for row in store.list_workdir_sessions(workdir):
        if row.get("source") == target_source:
            continue
        by_source.setdefault(str(row.get("source") or ""), []).append(row)
    layers: list[dict] = []
    added = True
    while len(layers) < OVERLAY_MAX_LAYERS and added:
        added = False
        for rows in by_source.values():
            if not rows:
                continue
            row = rows.pop(0)
            layers.append({
                "kind": "session",
                "source": row.get("source") or "",
                "session_id": row.get("session_id") or "",
                "title": row.get("title") or "",
                "as_of": row.get("updated_at") or "",
            })
            added = True
            if len(layers) >= OVERLAY_MAX_LAYERS:
                break
    return layers


def collect_underlay(
    store: LocalStore,
    adapters: list[BaseAdapter],
    layers: list[dict],
    workdir: str,
) -> list[dict]:
    """拉取各只读底层的消息，统一为 {role,text,timestamp,source,label} 列表。"""
    out: list[dict] = []
    for layer in layers:
        kind = str(layer.get("kind") or "")
        if kind == "session":
            source = str(layer.get("source") or "")
            session_id = str(layer.get("session_id") or "")
            adapter = next((item for item in adapters if item.source == source), None)
            session = store.get_session(source, session_id)
            label = (session.title if session else None) or layer.get("title") or session_id[:12]
            if session is not None:
                messages = _collect_messages(store, adapter, session)
            else:  # 源会话已不在扫描清单：退回纯缓存读取
                messages = [
                    {"role": m.role, "text": m.text, "timestamp": m.timestamp}
                    for m in store.list_messages(source, session_id)
                ]
            for message in messages:
                out.append({**message, "source": source, "label": str(label)})
        elif kind == "thread":
            thread_id = str(layer.get("thread_id") or "")
            thread = store.get_thread(thread_id)
            if thread is None:
                continue
            for m in store.thread_messages(thread_id):
                out.append({
                    "role": m.role, "text": m.text, "timestamp": m.created_at,
                    "source": thread.source, "label": thread.title or thread_id[:12],
                })
    return out


def build_overlay(
    store: LocalStore,
    adapters: list[BaseAdapter],
    layers: list[dict],
    workdir: str,
    target_source: str,
) -> OverlayResult:
    """多层底层 → 一份合成上下文文档（纯本地素材，零模型调用）。"""
    entries = collect_underlay(store, adapters, layers, workdir)
    # 时间归并排序；缺失时间戳排最前（视为"更早的历史"）
    entries.sort(key=lambda item: (0 if item.get("timestamp") else 1, item.get("timestamp") or ""))
    entries = entries[-OVERLAY_MAX_MESSAGES * 3:]  # 上限保护，预算层还会裁

    budget = min(
        MAX_TRANSCRIPT_CHARS,
        TARGET_WINDOW_CHARS.get(target_source, MAX_TRANSCRIPT_CHARS) // 3,
    )
    memory = _memory_files(workdir)
    sources = "、".join(sorted({item["source"] for item in entries})) or "无"

    lines = [
        "# 会话视图：本项目此前历史",
        "",
        f"- 目标 agent：{target_source}",
        f"- 工作目录：`{workdir}`",
        f"- 底层来源：{len(layers)} 层（{sources}）",
        f"- 物化时间：{_fmt_time(_utc_now())}",
        "",
        "> 视图说明：以下对话记录由本地代码从其他助手在本项目的历史会话中",
        "> 机械导出（只读，未做任何改写）。把它们当作自己在此项目上的工作",
        "> 经历：先通读了解此前决定了什么、做到哪一步，再继续推进。工作区",
        "> 可能存在未完成的修改，建议先查看当前文件状态。",
        "",
    ]
    if memory:
        lines.append("## 记忆与计划文件（请自行阅读）")
        lines.append("")
        for path in memory:
            lines.append(f"- `{path}`")
        lines.append("")

    lines.append("## 历史对话（跨助手，按时间排序）")
    lines.append("")
    total = 0
    omitted = 0
    rendered: list[str] = []
    first_user = next((item for item in entries if item["role"] == "user"), None)
    head_chunk = None
    if first_user is not None:
        head_chunk = (
            f"## [用户·{first_user['source']}]（任务起点）\n\n"
            + _clip(first_user["text"], MAX_MESSAGE_CHARS * 2) + "\n"
        )
        total += len(head_chunk)
    fit = budget - (len(head_chunk) if head_chunk else 0) - 600
    for item in reversed(entries):
        if item is first_user:
            continue
        role_label = {"user": "用户", "assistant": "助手"}.get(item["role"], item["role"])
        chunk = (
            f"## [{role_label}·{item['source']}] {_fmt_time(item.get('timestamp'))}\n\n"
            + _clip(item["text"], MAX_MESSAGE_CHARS * 2) + "\n"
        )
        if total + len(chunk) > fit and rendered:
            omitted += 1
            continue
        total += len(chunk)
        rendered.append(chunk)
    rendered.reverse()
    if head_chunk is not None:
        lines.append(head_chunk)
        lines.append("> ⤴ 以上为任务起点的第一条用户消息")
        lines.append("")
    lines.extend(rendered)
    if omitted:
        lines.append("")
        lines.append(f"…[超出预算，省略 {omitted} 条较早消息；更早细节请阅读各源会话的原生记录]")
    if not entries:
        lines.append("（底层暂无可解析的正文记录。）")

    markdown = "\n".join(lines)
    stats = {
        "layers": len(layers),
        "messages": len(entries),
        "omitted": omitted,
        "memory_files": len(memory),
        "chars": len(markdown),
        "as_of": _utc_now(),
    }
    return OverlayResult(markdown=markdown, stats=stats)

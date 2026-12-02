"""项目记忆三件套：`<workdir>/.session-trail/{PROJECT,DECISIONS,TASKS}.md`。

对标 Orbital 的五类记忆文件（PROJECT_STATE/DECISIONS/LESSONS/queue），
收敛为三件套：项目状态 / 决定与理由（append-only）/ 待办（含终态语义）。

写入纪律（第一期，交接驱动）：只在交接时初始化（源素材填充）与追加
TASKS 增量；不做回合结束的 record turn（第二版再上）。用户可用
`--no-memory` / SESSION_TRAIL_NO_MEMORY 整体关闭。

目录约定：新建统一使用隐藏目录 `.session-trail/`（与全局 `~/.session-trail/`
一致，不污染项目根目录）；若旧项目已存在 `session-trail/`，读取与增量写入
平滑兼容。

格式约定（供各 agent 直接阅读）：
- PROJECT.md：`## 当前状态` 正文段 + `## 下一步` 列表
- DECISIONS.md：`- <决定>（<理由>）` append-only，新条目追加在末尾
- TASKS.md：`- [ ] 任务` / `- [x] 已完成` / `- [!] 受阻: 原因`
"""

from __future__ import annotations

import os
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

MEMORY_DIR = ".session-trail"
LEGACY_MEMORY_DIR = "session-trail"
PROJECT_FILE = "PROJECT.md"
DECISIONS_FILE = "DECISIONS.md"
TASKS_FILE = "TASKS.md"

# Orbital 的结论：状态文件每轮重写、必须放最后注入（打不爆缓存前缀）——
# 本项目的注入顺序沿用：DECISIONS → TASKS → PROJECT。
INJECT_ORDER = (DECISIONS_FILE, TASKS_FILE, PROJECT_FILE)


def no_memory() -> bool:
    return os.environ.get("SESSION_TRAIL_NO_MEMORY", "").strip().lower() in {
        "1", "true", "yes", "on",
    }


def memory_dir(workdir: str | Path) -> Path:
    """新建记忆三件套的默认目录（隐藏目录 `.session-trail/`）。"""
    return Path(workdir).expanduser() / MEMORY_DIR


def resolve_memory_dir(workdir: str | Path) -> Path:
    """解析项目记忆目录：优先 `.session-trail/`，不存在时兼容旧 `session-trail/`。"""
    root = Path(workdir).expanduser()
    primary = root / MEMORY_DIR
    if primary.is_dir():
        return primary
    legacy = root / LEGACY_MEMORY_DIR
    if legacy.is_dir():
        return legacy
    return primary


@dataclass
class ProjectMemory:
    workdir: str
    project: str = ""
    decisions: str = ""
    tasks: str = ""
    missing: list[str] = field(default_factory=list)

    @property
    def exists(self) -> bool:
        return not self.missing or bool(self.project or self.decisions or self.tasks)

    def paths(self) -> list[str]:
        base = resolve_memory_dir(self.workdir)
        return [
            str(base / name)
            for name in (PROJECT_FILE, DECISIONS_FILE, TASKS_FILE)
            if name not in self.missing
        ]


def read_memory(workdir: str | Path) -> ProjectMemory:
    base = resolve_memory_dir(workdir)
    state = ProjectMemory(workdir=str(workdir))
    for attr, name in (
        ("project", PROJECT_FILE),
        ("decisions", DECISIONS_FILE),
        ("tasks", TASKS_FILE),
    ):
        path = base / name
        try:
            if path.is_file():
                setattr(state, attr, path.read_text(encoding="utf-8", errors="replace"))
            else:
                state.missing.append(name)
        except OSError:
            state.missing.append(name)
    return state


def _fmt_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC")


def initialize_memory(workdir: str | Path, source_label: str, brief: str) -> list[Path]:
    """交接驱动的三件套初始化：不存在才创建（绝不覆盖用户已有记忆）。

    新项目统一在 `.session-trail/` 下创建；若项目已有旧 `session-trail/` 目录则沿用，
    避免同一项目并存两套记忆目录。
    """
    base = resolve_memory_dir(workdir)
    base.mkdir(parents=True, exist_ok=True)
    created: list[Path] = []
    project_path = base / PROJECT_FILE
    if not project_path.exists():
        project_path.write_text(
            f"# 项目状态\n\n"
            f"- 初始化：{_fmt_now()}（由 {source_label} 的交接创建）\n"
            f"- 来源会话简报见交接线程附件\n\n"
            f"## 当前状态\n\n（由接管 agent 在了解现状后更新）\n\n"
            f"## 下一步\n\n（待补充）\n",
            encoding="utf-8",
        )
        created.append(project_path)
    decisions_path = base / DECISIONS_FILE
    if not decisions_path.exists():
        decisions_path.write_text(
            f"# 项目决定\n\n<!-- append-only：新决定追加在末尾，旧决定不删除 -->\n\n"
            f"- {_fmt_now()} 项目记忆初始化（来源：{source_label} 交接）\n",
            encoding="utf-8",
        )
        created.append(decisions_path)
    tasks_path = base / TASKS_FILE
    if not tasks_path.exists():
        tasks_path.write_text(
            f"# 待办\n\n"
            f"<!-- 语法：- [ ] 待办 / - [x] 已完成 / - [!] 受阻: 原因 -->\n\n"
            f"- [ ] 阅读交接简报与全量记录，确认任务现状\n",
            encoding="utf-8",
        )
        created.append(tasks_path)
    return created


# 各 agent 原生记忆文件的注入段标记：受管理内容包在 BEGIN/END 之间，
# 更新时只替换标记内的段——绝不碰 agent/用户写的原生内容。
BRIDGE_BEGIN = "<!-- session-trail:project-memory begin -->"
BRIDGE_END = "<!-- session-trail:project-memory end -->"

# 各 agent 读的项目记忆文件（按优先级；都在项目根，存在即注入）
NATIVE_MEMORY_FILES = ("AGENTS.md", "CLAUDE.md", "KIMI.md")


def _bridge_block(dir_name: str = MEMORY_DIR) -> str:
    """受管理的引用段：指向三件套，agent 每次会话自动读到。"""
    return (
        f"{BRIDGE_BEGIN}\n"
        "## 项目记忆（session-trail 维护）\n\n"
        "以下文件是本项目的权威记忆，任务开始时请先阅读，状态变化时同步更新：\n\n"
        f"- 项目状态：`{dir_name}/{PROJECT_FILE}`\n"
        f"- 已有决定：`{dir_name}/{DECISIONS_FILE}`\n"
        f"- 任务清单：`{dir_name}/{TASKS_FILE}`\n"
        f"{BRIDGE_END}\n"
    )


def sync_native_memory(workdir: str | Path) -> dict:
    """把三件套引用段注入/更新各 agent 原生记忆文件。

    - 文件不存在：创建（含引用段）
    - 存在但无标记段：在末尾追加（原生内容不动）
    - 已有标记段：原位替换（更新路径/说明）
    返回 {file: action}。
    """
    base = Path(workdir).expanduser()
    if not base.is_dir():
        return {}
    block = _bridge_block(resolve_memory_dir(base).name)
    actions: dict[str, str] = {}
    for name in NATIVE_MEMORY_FILES:
        path = base / name
        try:
            if not path.exists():
                path.write_text(
                    f"# {name}\n\n{block}\n", encoding="utf-8"
                )
                actions[name] = "created"
                continue
            content = path.read_text(encoding="utf-8", errors="replace")
            begin = content.find(BRIDGE_BEGIN)
            end = content.find(BRIDGE_END)
            if begin >= 0 and end > begin:
                # 原位替换标记段
                content = (
                    content[:begin] + block + content[end + len(BRIDGE_END):]
                )
                action = "updated"
            else:
                content = content.rstrip("\n") + "\n\n" + block + "\n"
                action = "appended"
            path.write_text(content, encoding="utf-8")
            actions[name] = action
        except OSError as error:
            actions[name] = f"error: {error}"
    return actions


def append_task_notes(workdir: str | Path, notes: list[str], source_label: str) -> bool:
    """交接收束时把待办增量追加进 TASKS.md（存在才写，不初始化）。"""
    if not notes:
        return False
    tasks_path = resolve_memory_dir(workdir) / TASKS_FILE
    if not tasks_path.is_file():
        return False
    lines = [f"- [ ] {note}（来自 {source_label} 交接）" for note in notes]
    try:
        existing = tasks_path.read_text(encoding="utf-8", errors="replace")
        tasks_path.write_text(existing.rstrip("\n") + "\n" + "\n".join(lines) + "\n", encoding="utf-8")
    except OSError:
        return False
    return True

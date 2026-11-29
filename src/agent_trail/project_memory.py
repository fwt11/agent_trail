"""项目记忆三件套：`<workdir>/session-trail/{PROJECT,DECISIONS,TASKS}.md`。

对标 Orbital 的五类记忆文件（PROJECT_STATE/DECISIONS/LESSONS/queue），
收敛为三件套：项目状态 / 决定与理由（append-only）/ 待办（含终态语义）。

写入纪律（第一期，交接驱动）：只在交接时初始化（源素材填充）与追加
TASKS 增量；不做回合结束的 record turn（第二版再上）。用户可用
`--no-memory` / AGENT_TRAIL_NO_MEMORY 整体关闭。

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

MEMORY_DIR = "session-trail"
# 0.7 及以前的旧目录名：读取时兼容（有旧无新则读旧），写入只用新目录
LEGACY_MEMORY_DIR = "agent-trail"
PROJECT_FILE = "PROJECT.md"
DECISIONS_FILE = "DECISIONS.md"
TASKS_FILE = "TASKS.md"

# Orbital 的结论：状态文件每轮重写、必须放最后注入（打不爆缓存前缀）——
# 本项目的注入顺序沿用：DECISIONS → TASKS → PROJECT。
INJECT_ORDER = (DECISIONS_FILE, TASKS_FILE, PROJECT_FILE)


def no_memory() -> bool:
    return os.environ.get("AGENT_TRAIL_NO_MEMORY", "").strip().lower() in {
        "1", "true", "yes", "on",
    }


def memory_dir(workdir: str | Path) -> Path:
    return Path(workdir).expanduser() / MEMORY_DIR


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
        base = memory_dir(self.workdir)
        return [
            str(base / name)
            for name in (PROJECT_FILE, DECISIONS_FILE, TASKS_FILE)
            if name not in self.missing
        ]


def read_memory(workdir: str | Path) -> ProjectMemory:
    base = memory_dir(workdir)
    legacy = Path(workdir) / LEGACY_MEMORY_DIR
    state = ProjectMemory(workdir=str(workdir))
    for attr, name in (
        ("project", PROJECT_FILE),
        ("decisions", DECISIONS_FILE),
        ("tasks", TASKS_FILE),
    ):
        path = base / name
        if not path.is_file():
            # 旧目录兼容：有旧无新则读旧
            legacy_path = legacy / name
            if legacy_path.is_file():
                path = legacy_path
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

    PROJECT 从简报头部提取标题与时间；TASKS 留空清单由 agent 维护；
    DECISIONS 记录初始化事实。
    """
    base = memory_dir(workdir)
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


def append_task_notes(workdir: str | Path, notes: list[str], source_label: str) -> bool:
    """交接收束时把待办增量追加进 TASKS.md（存在才写，不初始化）。"""
    if not notes:
        return False
    tasks_path = memory_dir(workdir) / TASKS_FILE
    if not tasks_path.is_file():
        return False
    lines = [f"- [ ] {note}（来自 {source_label} 交接）" for note in notes]
    try:
        existing = tasks_path.read_text(encoding="utf-8", errors="replace")
        tasks_path.write_text(existing.rstrip("\n") + "\n" + "\n".join(lines) + "\n", encoding="utf-8")
    except OSError:
        return False
    return True


def migrate_legacy_storage() -> bool:
    """一次性把 ~/.agent-trail 迁移到 ~/.session-trail（命令更名配套）。

    仅当旧目录存在且新目录不存在时执行（幂等）；失败返回 False 不阻断。
    """
    home = Path.home()
    legacy = home / ".agent-trail"
    target = home / ".session-trail"
    if not legacy.is_dir() or target.exists():
        return False
    try:
        import shutil

        shutil.move(str(legacy), str(target))
        return True
    except OSError:
        return False

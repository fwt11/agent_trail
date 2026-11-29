"""跨 Agent 技能统一管理。

调查结论（本机实证）：六家 agent 全部采用 Claude agent-skills 格式
（`skills/<name>/SKILL.md`，name+description frontmatter），差异只在
目录位置。本机另有 `~/.agents/skills` 枢纽（npx skills 生态，symlink
分发）。统一管理 = 路径映射 + symlink 安装/移除（与既有生态一致）。

启停机制各家方言不同（frontmatter 字段/插件开关/文件增删），本期不做。
"""

from __future__ import annotations

import re
import shutil
from pathlib import Path

# 六家 agent 的全局技能目录（home 相对）
AGENT_SKILL_DIRS: dict[str, str] = {
    "claude-code": ".claude/skills",
    "kimi-code": ".kimi-code/skills",
    "zcode": ".zcode/skills",
    "minimax-code": ".minimax/skills",
    "codebuddy": ".codebuddy/skills",
    "opencode": ".config/opencode/skills",
}
AGENT_LABELS: dict[str, str] = {
    "claude-code": "Claude Code",
    "kimi-code": "Kimi Code",
    "zcode": "ZCode",
    "minimax-code": "MiniMax Code",
    "codebuddy": "CodeBuddy",
    "opencode": "OpenCode",
}
HUB_DIR = ".agents/skills"
MAX_SCAN_ENTRIES = 500


def _parse_frontmatter(skill_md: Path) -> dict:
    """stdlib 解析 SKILL.md frontmatter（--- 块内 key: value 行）。"""
    try:
        head = skill_md.read_text(encoding="utf-8", errors="replace")[:4000]
    except OSError:
        return {}
    match = re.match(r"^---\s*\n(.*?)\n---", head, re.S)
    if not match:
        return {}
    fields: dict[str, str] = {}
    current_key = None
    current_value: list[str] = []
    for line in match.group(1).splitlines():
        pair = re.match(r"^([A-Za-z][\w-]*):\s*(.*)$", line)
        if pair:
            if current_key:
                fields[current_key] = " ".join(current_value).strip()
            current_key = pair.group(1).lower()
            value = pair.group(2).strip()
            current_value = [] if value in (">-", "|-", ">") else [value]
        elif current_key is not None and line.startswith(("  ", "\t")):
            current_value.append(line.strip())
        elif current_key is not None:
            fields[current_key] = " ".join(current_value).strip()
            current_key = None
            current_value = []
    if current_key:
        fields[current_key] = " ".join(current_value).strip()
    return fields


def _skill_entry(skill_dir: Path) -> dict | None:
    skill_md = skill_dir / "SKILL.md"
    if not skill_md.is_file():
        return None
    fields = _parse_frontmatter(skill_md)
    return {
        "name": fields.get("name") or skill_dir.name,
        "description": fields.get("description", ""),
        "path": str(skill_dir),
    }


def _entries_of(directory: Path) -> dict[str, dict]:
    if not directory.is_dir():
        return {}
    entries: dict[str, dict] = {}
    for child in sorted(directory.iterdir(), key=lambda item: item.name.lower()):
        if len(entries) >= MAX_SCAN_ENTRIES:
            break
        if not child.is_dir() and not child.is_symlink():
            continue
        entry = _skill_entry(child)
        if entry is not None:
            entry["kind"] = "symlink" if child.is_symlink() else "entity"
            if child.is_symlink():
                entry["target"] = str(child.resolve())
            entries[child.name] = entry
    return entries


def scan_skills(home: Path) -> dict:
    """扫描六家目录与共享枢纽，输出 技能×agent 矩阵。"""
    hub_entries = _entries_of(home / HUB_DIR)
    per_agent: dict[str, dict[str, dict]] = {}
    for source, rel in AGENT_SKILL_DIRS.items():
        per_agent[source] = _entries_of(home / rel)
    # 矩阵：以枢纽与各家出现的全部技能名并集为行
    all_names = sorted(set(hub_entries) | set().union(*(set(v) for v in per_agent.values())) or set())
    skills = []
    for name in all_names:
        hub = hub_entries.get(name)
        present: dict[str, dict] = {}
        for source, entries in per_agent.items():
            entry = entries.get(name)
            if entry is not None:
                present[source] = {"kind": entry["kind"], "path": entry["path"]}
        skills.append({
            "id": name,
            "name": (hub or next(iter(per_agent[s][name] for s in AGENT_SKILL_DIRS if name in per_agent[s])))["name"],
            "description": (hub or next(iter(per_agent[s][name] for s in AGENT_SKILL_DIRS if name in per_agent[s]))).get("description", ""),
            "in_hub": hub is not None,
            "hub_path": hub["path"] if hub else None,
            "present": present,
        })
    agents = [
        {"source": source, "label": AGENT_LABELS.get(source, source), "dir": str(home / rel)}
        for source, rel in AGENT_SKILL_DIRS.items()
    ]
    return {"hub": str(home / HUB_DIR), "agents": agents, "skills": skills}


def install_skill(home: Path, skill_path: str, agents: list[str]) -> dict:
    """把技能 symlink 进各目标 agent 的全局技能目录（与 npx skills 生态一致）。"""
    skill_dir = Path(skill_path)
    if not skill_dir.is_dir() or not (skill_dir / "SKILL.md").is_file():
        raise ValueError("invalid skill directory")
    installed: list[str] = []
    skipped: list[str] = []
    for source in agents:
        rel = AGENT_SKILL_DIRS.get(source)
        if rel is None:
            continue
        target_dir = home / rel
        target_dir.mkdir(parents=True, exist_ok=True)
        link = target_dir / skill_dir.name
        if link.is_symlink() or link.exists():
            skipped.append(source)
            continue
        link.symlink_to(skill_dir)
        installed.append(source)
    return {"installed": installed, "skipped": skipped}


def remove_skill(home: Path, skill_name: str, agents: list[str], confirm_entity: bool = False) -> dict:
    """移除技能条目：symlink 直接删；实体目录必须 confirm_entity 才删。"""
    removed: list[str] = []
    skipped_entity: list[str] = []
    for source in agents:
        rel = AGENT_SKILL_DIRS.get(source)
        if rel is None:
            continue
        link = (home / rel) / skill_name
        if link.is_symlink():
            link.unlink()
            removed.append(source)
        elif link.is_dir():
            if confirm_entity:
                shutil.rmtree(link)
                removed.append(source)
            else:
                skipped_entity.append(source)
    return {"removed": removed, "skipped_entity": skipped_entity}

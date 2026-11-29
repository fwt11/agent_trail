"""Agent 额度感知：事实模型 + 持久化 + 采集。

设计原则（照抄 Orbital quota_store，spec 099/197）：
- 额度是**显示数据**：永不进入消息、索引、交接文档或任何上下文
- 诚实规则：无快照 = 无信息（绝不显示"正常"）；数字一律是剩余量（油表）；
  重置时间已过的窗口作废
- limited 事实模型：一个 agent 至多一条 `limited + resets_at`；只有
  KNOWN 未来重置时间才影响避让选择

采集路径按 agent 探明度分阶段：
- claude-code：one-shot stream-json 的 rate_limit_event（push-only，
  Orbital 证实"在花一轮去问之前什么都不知道"——我们同构：只在真实
  回合中被动捕获，绝不主动探测）
- 其余 agent：ACP 协议未证实额度信号前如实标"未知"
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path

STATE_FILE = "quota-state.json"
# Claude 5 小时窗；weekly 由事件自带 kind 区分
_CLAUDE_WINDOW_KINDS = {
    "five_hour": "five_hour",
    "seven_day": "weekly",
    "seven_day_opus": "weekly_opus",
    "seven_day_sonnet": "weekly_sonnet",
}


def state_path(data_dir: Path) -> Path:
    return data_dir / STATE_FILE


def _load(data_dir: Path) -> dict:
    try:
        data = json.loads(state_path(data_dir).read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, json.JSONDecodeError, UnicodeDecodeError):
        return {}


def _save(data_dir: Path, state: dict) -> None:
    try:
        state_path(data_dir).parent.mkdir(parents=True, exist_ok=True)
        state_path(data_dir).write_text(
            json.dumps(state, ensure_ascii=False), encoding="utf-8"
        )
    except OSError:
        pass  # 持久化失败不影响显示（内存态仍在）


def _window_alive(resets_at: float | None, now: float) -> bool:
    return resets_at is None or resets_at > now


def note_rate_limit_event(data_dir: Path, source: str, event: dict) -> None:
    """被动捕获 claude-code 的 rate_limit_event（一轮对话零额外调用）。

    事件样例（SDK raw.unifiedWindows）：{"five_hour": {"utilization": 0.33,
    "resets_at": 1760000000}, ...} 或顶层 {"utilization": ..., "resets_at": ...}。
    """
    if source != "claude-code":
        return
    raw = event.get("raw") if isinstance(event.get("raw"), dict) else event
    now = time.time()
    state = _load(data_dir)
    entry = state.setdefault(source, {"windows": {}, "limited": False, "resets_at": None})
    windows = entry.setdefault("windows", {})
    unified = raw.get("unifiedWindows") if isinstance(raw.get("unifiedWindows"), dict) else {}
    items = unified.items() if unified else [("five_hour", raw)]
    for kind, window in items:
        mapped = _CLAUDE_WINDOW_KINDS.get(str(kind))
        if mapped is None or not isinstance(window, dict):
            continue
        utilization = window.get("utilization")
        resets = window.get("resets_at")
        if not isinstance(utilization, (int, float)):
            continue
        windows[mapped] = {
            "used_pct": max(0, min(100, round(float(utilization) * 100))),
            "resets_at": float(resets) if isinstance(resets, (int, float)) else None,
        }
    # primary 窗口（five_hour）驱动 limited 事实
    primary = windows.get("five_hour") or {}
    used = primary.get("used_pct")
    if used is not None:
        entry["limited"] = used >= 100
        entry["resets_at"] = primary.get("resets_at")
    entry["observed_at"] = now
    _save(data_dir, state)


def snapshot(data_dir: Path, now: float | None = None) -> dict:
    """读出显示快照：过期窗口作废、过期 limited 失效、无数据 = 未知。"""
    now = now if now is not None else time.time()
    state = _load(data_dir)
    out: dict[str, dict] = {}
    for source, entry in state.items():
        windows = {}
        for kind, window in (entry.get("windows") or {}).items():
            if not _window_alive(window.get("resets_at"), now):
                continue
            windows[kind] = window
        limited = bool(entry.get("limited"))
        resets_at = entry.get("resets_at")
        if limited and not _window_alive(resets_at, now):
            limited = False  # 重置时间已过：limited 失效（诚实规则）
        if not windows and not limited:
            continue  # 全部过期：这条 agent 就是"无信息"
        observed_at = entry.get("observed_at")
        out[source] = {
            "limited": limited,
            "resets_at": resets_at,
            "windows": windows,
            "observed_at": observed_at,
            "age_seconds": round(now - observed_at, 1) if isinstance(observed_at, (int, float)) else None,
        }
    return out


def prefer_not_limited(sources: list[str], data_dir: Path) -> str | None:
    """从候选里选第一个未受限的（KNOWN 重置时间才算受限）；全受限返回 None。"""
    snap = snapshot(data_dir)
    limited = {s for s, info in snap.items() if info.get("limited")}
    for source in sources:
        if source not in limited:
            return source
    return None

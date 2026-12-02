from __future__ import annotations

import importlib.metadata
import re
from pathlib import Path

_PACKAGE = "session-trail"


def _read_source_version() -> str | None:
    """源码 / editable 布局下直读仓库 pyproject.toml，避免 dist-info 滞后或缺失。"""
    try:
        pyproject = Path(__file__).resolve().parents[2] / "pyproject.toml"
    except IndexError:
        return None
    if not pyproject.is_file():
        return None
    try:
        text = pyproject.read_text(encoding="utf-8")
    except OSError:
        return None
    if not re.search(r'(?m)^name\s*=\s*["\']session-trail["\']', text):
        return None
    match = re.search(r'(?m)^version\s*=\s*["\']([^"\']+)["\']', text)
    return match.group(1) if match else None


def _resolve_version() -> str:
    source_version = _read_source_version()
    if source_version:
        return source_version
    try:
        return importlib.metadata.version(_PACKAGE)
    except importlib.metadata.PackageNotFoundError:
        return "0.0.0"


__version__ = _resolve_version()

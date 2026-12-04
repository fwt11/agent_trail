"""PyPI 版本检查与升级执行。

隐私与安全边界：
- 版本检查只向 pypi.org 查询本包的最新版本号（元数据查询，不携带任何
  用户数据），结果缓存一天；`--no-update-check` / SESSION_TRAIL_NO_UPDATE_CHECK
  可整体关闭
- 升级必须由用户显式触发（托盘菜单 / `session-trail update`），不做静默
  自动更新——适配器在追赶各 agent 的数据格式，静默升级可能在用户不知情
  时改变行为
- 升级只面向本包实际所在的非系统环境（PyApp 启动器 / pipx / venv / 可写
  用户环境）；托盘借系统 Python 跑 GTK 时透传原解释器身份，绝不向系统
  受管环境（PEP 668）或不可写系统目录执行/提示 pip install
"""

from __future__ import annotations

import importlib.metadata
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import sysconfig
import time
import urllib.request
from pathlib import Path

PACKAGE = "session-trail"
PYPI_URL = f"https://pypi.org/pypi/{PACKAGE}/json"
CHECK_INTERVAL_SECONDS = 86400.0
FETCH_TIMEOUT = 10.0
UPGRADE_TIMEOUT = 900.0


def no_update_check() -> bool:
    return os.environ.get("SESSION_TRAIL_NO_UPDATE_CHECK", "").strip().lower() in {"1", "true", "yes", "on"}


def current_version() -> str | None:
    from . import _read_source_version

    source_version = _read_source_version()
    if source_version:
        return source_version
    try:
        return importlib.metadata.version(PACKAGE)
    except importlib.metadata.PackageNotFoundError:
        return None


def _version_tuple(value: str) -> tuple[int, ...]:
    """0.6.0 → (0, 6, 0)；容忍 0.6.0rc1/a2.post3 等后缀（数字段取整）。"""
    parts: list[int] = []
    for chunk in value.strip().split("."):
        digits = ""
        for char in chunk:
            if char.isdigit():
                digits += char
            else:
                break
        parts.append(int(digits) if digits else 0)
    return tuple(parts) if parts else (0,)


def has_update(current: str | None, latest: str | None) -> bool:
    if not current or not latest:
        return False
    return _version_tuple(latest) > _version_tuple(current)


def _cache_path(data_dir: Path) -> Path:
    return data_dir / "update-check.json"


def read_cache(data_dir: Path) -> dict | None:
    try:
        data = json.loads(_cache_path(data_dir).read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else None
    except (OSError, json.JSONDecodeError, UnicodeDecodeError):
        return None


def write_cache(data_dir: Path, latest: str | None, error: str | None = None) -> None:
    try:
        _cache_path(data_dir).parent.mkdir(parents=True, exist_ok=True)
        _cache_path(data_dir).write_text(
            json.dumps(
                {"latest": latest, "checked_at": time.time(), "error": error},
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
    except OSError:
        pass


def cache_age(data_dir: Path) -> float | None:
    """缓存年龄（秒）；无缓存返回 None。"""
    cached = read_cache(data_dir)
    if cached is None:
        return None
    return max(0.0, time.time() - float(cached.get("checked_at") or 0))  # 缓存失败不影响功能


def latest_version(data_dir: Path, *, force: bool = False) -> str | None:
    """查询 PyPI 最新版本；缓存一天。网络失败时返回陈旧缓存或 None。"""
    cached = read_cache(data_dir)
    if (
        not force
        and cached is not None
        and time.time() - float(cached.get("checked_at") or 0) < CHECK_INTERVAL_SECONDS
    ):
        return cached.get("latest")
    try:
        request = urllib.request.Request(PYPI_URL, headers={"User-Agent": f"{PACKAGE}"})
        with urllib.request.urlopen(request, timeout=FETCH_TIMEOUT) as response:
            data = json.loads(response.read().decode("utf-8"))
        latest = str(data.get("info", {}).get("version") or "") or None
        write_cache(data_dir, latest)
        return latest
    except (OSError, json.JSONDecodeError, UnicodeDecodeError, KeyError) as error:
        # 网络失败：保留陈旧缓存并记录错误，供诊断（托盘/状态端点可见）。
        write_cache(data_dir, cached.get("latest") if cached else None,
                    error=f"{type(error).__name__}")
        return cached.get("latest") if cached else None


def _in_venv() -> bool:
    return sys.prefix != sys.base_prefix or hasattr(sys, "real_prefix")


def _is_writable_dir(path: Path) -> bool:
    probe = path
    while not probe.exists() and probe.parent != probe:
        probe = probe.parent
    return probe.is_dir() and os.access(probe, os.W_OK)


def _path_in_pipx(raw: str | None) -> bool:
    if not raw:
        return False
    path = Path(raw)
    if "pipx" in path.parts:
        return True
    try:
        return "pipx" in path.resolve().parts
    except OSError:
        return False


def _is_pipx() -> bool:
    candidates = (
        sys.prefix,
        sys.executable,
        os.environ.get("SESSION_TRAIL_ORIGIN_PYTHON"),
        os.environ.get("SESSION_TRAIL_ORIGIN_BIN"),
        __file__,
        shutil.which("session-trail"),
    )
    return any(_path_in_pipx(item) for item in candidates)


def _pyapp_launcher() -> Path | None:
    """PyApp 启动器可执行文件路径；不在 PyApp 环境时返回 None。

    PyApp 运行时向子进程注入 PYAPP（默认值恒为 1）；本项目的启动器以
    PYAPP_PASS_LOCATION=true 构建，使 PYAPP 携带启动器自身路径——
    `self update` 必须在启动器本体上执行。
    """
    raw = os.environ.get("PYAPP", "")
    if not raw:
        return None
    path = Path(raw)
    return path if path.is_file() else None


def _pyapp_self_update_cmd() -> list[str] | None:
    self_cmd = os.environ.get("PYAPP_COMMAND_NAME") or "self"  # 命令组名由启动器经 PYAPP_COMMAND_NAME 暴露
    launcher = _pyapp_launcher()
    if launcher is None:
        return None
    return [str(launcher), self_cmd, "update"]


def _externally_managed() -> bool:
    """PEP 668：系统受管环境直接 pip install 会被拒绝。

    PEP 668 标记位于 stdlib/EXTERNALLY-MANAGED（如 /usr/lib/python3.12/EXTERNALLY-MANAGED）；
    由系统 Python 派生的 venv 共享同一 stdlib 路径，但自身不属于受管环境。
    """
    if _in_venv():
        return False
    stdlib = Path(sysconfig.get_path("stdlib"))
    return (stdlib / "EXTERNALLY-MANAGED").is_file() or (stdlib.parent / "EXTERNALLY-MANAGED").is_file()


def _current_env_writable() -> bool:
    """当前解释器环境是否可安全执行 pip install（非系统受管、site-packages 可写）。"""
    if _externally_managed():
        return False
    purelib = sysconfig.get_path("purelib")
    return bool(purelib) and _is_writable_dir(Path(purelib))


def _bin_dir_is_safe_target(bin_dir: Path) -> bool:
    """判断某个 bin/Scripts 目录所属环境是否可写且非 PEP 668 系统受管环境。"""
    if not _is_writable_dir(bin_dir):
        return False
    prefix = bin_dir.parent if bin_dir.name.lower() in ("bin", "scripts") else bin_dir
    if (prefix / "pyvenv.cfg").is_file():
        return True
    lib_dir = prefix / "lib"
    if (lib_dir / "EXTERNALLY-MANAGED").is_file():
        return False
    if lib_dir.is_dir():
        try:
            if any(child.is_file() for child in lib_dir.glob("python*/EXTERNALLY-MANAGED")):
                return False
        except OSError:
            return False
    return True


def _pip_in_bin_dir(bin_dir: Path) -> Path | None:
    names = ("pip.exe", "pip3.exe", "pip", "pip3") if os.name == "nt" else ("pip", "pip3")
    for name in names:
        candidate = bin_dir / name
        if candidate.is_file():
            return candidate
    return None


def _shebang_interpreter(script: Path) -> Path | None:
    try:
        first = script.open("rb").readline(512).decode("utf-8", errors="replace").strip()
    except OSError:
        return None
    if not first.startswith("#!"):
        return None
    parts = first[2:].strip().split()
    if not parts:
        return None
    if Path(parts[0]).name == "env" and len(parts) >= 2:
        resolved = shutil.which(parts[1])
        return Path(resolved) if resolved else None
    return Path(parts[0])


def _pip_cmd_for_python(python_path: Path) -> list[str] | None:
    if not python_path.is_file():
        return None
    if not _bin_dir_is_safe_target(python_path.parent):
        return None
    if _pip_in_bin_dir(python_path.parent) is None:
        return None
    return [str(python_path), "-m", "pip", "install", "--upgrade", PACKAGE]


def _pip_cmd_for_bin_dir(bin_dir: Path) -> list[str] | None:
    if not _bin_dir_is_safe_target(bin_dir):
        return None
    sibling_pip = _pip_in_bin_dir(bin_dir)
    if sibling_pip is None:
        return None
    py_names = ("python.exe", "python3.exe") if os.name == "nt" else ("python3", "python")
    for name in py_names:
        py = bin_dir / name
        if py.is_file():
            return [str(py), "-m", "pip", "install", "--upgrade", PACKAGE]
    return [str(sibling_pip), "install", "--upgrade", PACKAGE]


def _pip_cmd_for_launcher(trail_path: Path) -> list[str] | None:
    if not trail_path.is_file():
        return None
    shebang_py = _shebang_interpreter(trail_path)
    if shebang_py is not None:
        return _pip_cmd_for_python(shebang_py)
    return _pip_cmd_for_bin_dir(trail_path.parent)


def _site_packages_env_bin() -> Path | None:
    """若本包安装在某虚拟/用户环境的 site-packages 下，返回其 bin/Scripts 目录。"""
    for parent in Path(__file__).resolve().parents:
        if parent.name != "site-packages":
            continue
        if parent.parent.name.lower() == "lib":
            prefix = parent.parent.parent
        elif parent.parent.name.startswith("python") and parent.parent.parent.name.lower() in ("lib", "lib64"):
            prefix = parent.parent.parent.parent
        else:
            continue
        for subdir in ("Scripts", "bin") if os.name == "nt" else ("bin",):
            candidate = prefix / subdir
            if candidate.is_dir():
                return candidate
    return None


def _installing_pip_command() -> list[str] | None:
    """找一条能升级**本包所在环境**的 pip 命令；绝不回退到系统/受管 Python。

    优先级：
    1. 托盘重执行前透传的原解释器/启动器（SESSION_TRAIL_ORIGIN_PYTHON / _BIN）
    2. 本包所在 site-packages 反推的环境
    3. PATH 上的 session-trail 启动器所属环境
    4. 当前解释器（仅限非重执行、非 PEP 668 受管、site-packages 可写）
    """
    origin_py = os.environ.get("SESSION_TRAIL_ORIGIN_PYTHON")
    if origin_py:
        cmd = _pip_cmd_for_python(Path(origin_py))
        if cmd is not None:
            return cmd

    origin_bin = os.environ.get("SESSION_TRAIL_ORIGIN_BIN")
    if origin_bin:
        cmd = _pip_cmd_for_launcher(Path(origin_bin))
        if cmd is not None:
            return cmd

    pkg_bin = _site_packages_env_bin()
    if pkg_bin is not None:
        cmd = _pip_cmd_for_bin_dir(pkg_bin)
        if cmd is not None:
            return cmd

    trail = shutil.which("session-trail")
    if trail:
        cmd = _pip_cmd_for_launcher(Path(trail))
        if cmd is not None:
            return cmd

    if (
        not os.environ.get("SESSION_TRAIL_TRAY_REEXEC")
        and _current_env_writable()
        and importlib.util.find_spec("pip") is not None
    ):
        return [sys.executable, "-m", "pip", "install", "--upgrade", PACKAGE]
    return None


def upgrade_plan() -> dict | None:
    """返回升级命令计划；None 表示该环境无法自升级（附手动提示）。"""
    pyapp_cmd = _pyapp_self_update_cmd()
    if pyapp_cmd is not None:
        # PyApp 优先于一切 pip/pipx/原解释器分支：托盘重执行（os.execv）会
        # 继承 PYAPP，PyApp 托管的 venv 必须经启动器 self update 维护
        return {"kind": "pyapp", "cmd": pyapp_cmd}
    if os.environ.get("PYAPP"):
        # 处于 PyApp 环境但拿不到启动器路径（非本项目 PASS_LOCATION 构建）：
        # 不允许 pip 直改 PyApp 托管的 venv，诚实降级为手动提示
        return None
    if _is_pipx() and shutil.which("pipx"):
        return {"kind": "pipx", "cmd": ["pipx", "upgrade", PACKAGE]}
    pip_cmd = _installing_pip_command()
    if pip_cmd is not None:
        return {"kind": "pip", "cmd": pip_cmd}
    return None


def manual_hint() -> str:
    pyapp_cmd = _pyapp_self_update_cmd()
    if pyapp_cmd is not None:
        return " ".join(pyapp_cmd)
    if os.environ.get("PYAPP"):
        return "通过 PyApp 启动器执行 self update（如 <启动器路径> self update）"
    if _is_pipx():
        return "pipx upgrade session-trail"
    origin_py = os.environ.get("SESSION_TRAIL_ORIGIN_PYTHON")
    if origin_py and Path(origin_py).is_file() and _bin_dir_is_safe_target(Path(origin_py).parent):
        return f"{origin_py} -m pip install --upgrade session-trail"
    if os.environ.get("SESSION_TRAIL_TRAY_REEXEC") or not _current_env_writable():
        return "在虚拟环境中执行 pip install --upgrade session-trail（或 pipx upgrade session-trail）"
    return f"{sys.executable} -m pip install --upgrade session-trail"


def run_upgrade(cmd: list[str], on_line=None, timeout: float = UPGRADE_TIMEOUT) -> tuple[bool, str]:
    """执行升级命令，逐行回调输出；返回 (是否成功, 汇总输出)。"""
    lines: list[str] = []
    try:
        process = subprocess.Popen(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
    except OSError as error:
        return False, f"failed to start: {error}"
    assert process.stdout is not None
    deadline = time.monotonic() + timeout
    for line in process.stdout:
        stripped = line.rstrip("\r\n")
        lines.append(stripped)
        if on_line is not None:
            try:
                on_line(stripped)
            except Exception:
                pass
        if time.monotonic() > deadline:
            process.kill()
            lines.append(f"[timed out after {int(timeout)}s]")
            break
    code = process.wait(timeout=30)
    return code == 0, "\n".join(lines[-80:])

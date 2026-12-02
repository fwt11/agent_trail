#!/usr/bin/env python3
"""Agent 足迹 — 系统托盘壳（Linux / GI）。

以子进程方式管理 `session-trail serve`，在内嵌 WebKit 窗口中展示控制台，
并在系统托盘（StatusNotifierItem）提供菜单。本文件不 import session_trail：
可执行文件经 PATH 或环境变量 SESSION_TRAIL_BIN 解析，因此壳可以运行在带
GI 绑定的系统 Python 上（python3-gi + gir1.2-ayatanaappindicator3-0.1
+ gir1.2-webkit2-4.1），而后端继续使用任意装有 session-trail 的解释器。

TrailCore 是平台无关的子进程管理器，不依赖 GUI，可单独测试；
TrayApp 是 GTK 胶水。Windows/macOS 后端（pystray + pywebview）预留为
同接口替换。
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

if os.name == "posix":
    import fcntl


def _lock_fd(fd: int) -> None:
    """阻塞式位置锁的平台分派（单实例检测用，非阻塞尝试）。"""
    if os.name == "posix":
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    else:
        import msvcrt
        os.lseek(fd, 0, os.SEEK_SET)
        msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)


def _unlock_fd(fd: int) -> None:
    if os.name == "posix":
        fcntl.flock(fd, fcntl.LOCK_UN)
    else:
        import msvcrt
        os.lseek(fd, 0, os.SEEK_SET)
        msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)

def _detect_locale() -> str:
    override = os.environ.get("SESSION_TRAIL_LANG")
    if override:
        return "zh-CN" if override.lower().startswith("zh") else "en"
    for name in ("LC_ALL", "LC_MESSAGES", "LANG"):
        value = os.environ.get(name, "")
        if value:
            return "zh-CN" if value.lower().startswith("zh") else "en"
    return "en"


LOCALE = _detect_locale()

STRINGS = {
    "zh-CN": {
        "app.title": "Agent 足迹",
        "app.tooltip": "跨 Agent 的工作足迹时间线",
        "status.no_agent": "状态：未找到 session-trail（请安装或设置 SESSION_TRAIL_BIN）",
        "status.running": "状态：运行中 · 127.0.0.1:{port}",
        "status.starting": "状态：启动中…",
        "status.crashed": "状态：异常退出（已自动重试 {n} 次）",
        "status.stopped": "状态：已停止",
        "status.version": "版本 v{v} · {status}",
        "menu.about": "关于 session-trail",
        "menu.open": "打开控制台",
        "menu.refresh": "立即刷新",
        "menu.stop": "停止服务",
        "menu.start": "启动服务",
        "menu.autostart": "开机自启",
        "menu.upgrade": "升级到 {v}",
        "menu.upgrading": "升级中…",
        "menu.check_update": "检查更新",
        "menu.checking": "检查中…",
        "menu.up_to_date": "已是最新（{v}）",
        "menu.restart_tray": "重启托盘（生效新版本）",
        "menu.quit": "退出",
        "install.removed": "已移除 {path}",
        "install.done": "已安装 {path}",
        "error.no_icon": "缺少图标文件：{path}",
        "error.already_running": "Agent 足迹 托盘已在运行",
        "error.no_gi": "缺少 GI 绑定，无法启动托盘：",
        "error.original": "原始错误：{error}",
    },
    "en": {
        "app.title": "Agent Trail",
        "app.tooltip": "Cross-agent work timeline",
        "status.no_agent": "Status: session-trail not found (install it or set SESSION_TRAIL_BIN)",
        "status.running": "Status: running · 127.0.0.1:{port}",
        "status.starting": "Status: starting…",
        "status.crashed": "Status: exited unexpectedly ({n} automatic retries)",
        "status.stopped": "Status: stopped",
        "status.version": "v{v} · {status}",
        "menu.about": "About session-trail",
        "menu.open": "Open console",
        "menu.refresh": "Refresh now",
        "menu.stop": "Stop service",
        "menu.start": "Start service",
        "menu.autostart": "Launch at login",
        "menu.upgrade": "Upgrade to {v}",
        "menu.upgrading": "Upgrading…",
        "menu.check_update": "Check for updates",
        "menu.checking": "Checking…",
        "menu.up_to_date": "Up to date ({v})",
        "menu.restart_tray": "Restart tray to apply",
        "menu.quit": "Quit",
        "install.removed": "Removed {path}",
        "install.done": "Installed {path}",
        "error.no_icon": "Missing icon file: {path}",
        "error.already_running": "Agent Trail tray is already running",
        "error.no_gi": "Missing GI bindings, cannot start the tray:",
        "error.original": "Original error: {error}",
    },
}


def tr(key: str, **params) -> str:
    text = STRINGS[LOCALE].get(key) or STRINGS["en"].get(key) or key
    for name, value in params.items():
        text = text.replace("{" + name + "}", str(value))
    return text


LOCK_PATH = Path.home() / ".session-trail" / "tray.lock"


def resolve_cli_command() -> list[str]:
    """定位 session-trail CLI 的启动命令（desktop Exec/自启用）。

    PATH 上的 console_scripts 优先（验证其解释器存活——editable 安装
    的 shim 依赖创建它的 venv，venv 消失即死链）；随后用户 bin 常见
    位置；都不稳时用当前解释器 `-m session_trail`（只依赖解释器本身）。
    """
    found = shutil.which("session-trail")
    if found and Path(found).is_file():
        # console_scripts 是 python 脚本，shebang 指向创建它的解释器；
        # 解释器不在了 = shim 死了，跳过
        try:
            shebang = Path(found).open("rb").readline().decode("utf-8", errors="replace")
            if shebang.startswith("#!"):
                interpreter = shebang[2:].strip()
                interpreter_path = interpreter.split(" ")[0]
                if interpreter_path and not Path(interpreter_path).exists():
                    found = None  # 死 shim
        except OSError:
            found = None
    if found:
        return [found]
    home = Path.home()
    for directory in (
        home / ".local" / "bin",
        home / ".local" / "share" / "mise" / "shims",
        home / ".cargo" / "bin",
        Path(sys.prefix) / "bin",
    ):
        candidate = Path(directory) / "session-trail"
        try:
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return [str(candidate)]
        except OSError:
            continue
    return [sys.executable, "-m", "session_trail"]
# 单实例"再显示一次"请求文件：desktop 图标第二次点击时，新进程发现
# 托盘已在运行，写此文件后退出；运行中的托盘轮询到即打开控制台窗口。
SHOW_REQUEST_PATH = Path.home() / ".session-trail" / "tray.show"


def request_show_in_running_instance() -> bool:
    """托盘已在运行时写入显示请求；返回是否写入成功。"""
    try:
        SHOW_REQUEST_PATH.parent.mkdir(parents=True, exist_ok=True)
        SHOW_REQUEST_PATH.write_text(f"{os.getpid()}\n", encoding="utf-8")
        return True
    except OSError:
        return False
LOG_PATH = Path.home() / ".session-trail" / "tray.log"
AUTOSTART_PATH = Path.home() / ".config" / "autostart" / "session-trail-tray.desktop"
APP_MENU_PATH = Path.home() / ".local" / "share" / "applications" / "session-trail-tray.desktop"

MODULE_DIR = Path(__file__).resolve().parent
ICON_PATH = MODULE_DIR / "icon.png"
DESKTOP_TEMPLATE = MODULE_DIR / "desktop.template"

URL_RE = re.compile(r"^http://127\.0\.0\.1:(\d+)/\?key=(\S+)$")


def emit(event: dict) -> None:
    """把事件按 JSON 行打到 stdout，供调试与端到端断言。"""
    print(json.dumps(event, ensure_ascii=False), flush=True)


def _looks_executable(path: str) -> bool:
    candidate = Path(path)
    return candidate.is_file() and os.access(candidate, os.X_OK)


# ---- 应用内升级（PyPI）------------------------------------------------
# 每日一次检查 PyPI 最新版本（仅版本号元数据，可 SESSION_TRAIL_NO_UPDATE_CHECK
# 关闭）；升级必须用户从菜单显式触发，编排为 停 serve → pip/pipx 升级 →
# 重启 serve。托盘自身重启后才完全生效（菜单提供重启项）。

_UPDATE_DATA_DIR = Path.home() / ".session-trail"


def _current_version() -> str:
    try:
        from .. import update as _update_mod

        return _update_mod.current_version() or "dev"
    except Exception:
        return "dev"


class UpdateState:
    """双后端共用的升级状态与编排。"""

    def __init__(self) -> None:
        self.latest: str | None = None
        self.upgrading = False
        self.upgraded = False
        self.checking = False
        self.checked = False  # 本次运行至少点过一次"检查更新"（供反馈）
        self.failed_hint: str | None = None

    @property
    def current(self) -> str | None:
        try:
            from .. import update as upd

            return upd.current_version()
        except Exception:
            return None

    @property
    def has_update(self) -> bool:
        if not self.latest:
            return False
        try:
            from .. import update as upd
        except Exception:
            return False
        return upd.has_update(upd.current_version(), self.latest)

    def check(self, force: bool = False) -> None:
        try:
            from .. import update as upd
        except Exception:
            return
        if upd.no_update_check():
            return
        self.checking = True
        try:
            self.latest = upd.latest_version(_UPDATE_DATA_DIR, force=force) or None
        finally:
            self.checking = False
        self.checked = True

    def run(self, rebuild) -> None:
        """编排升级：停 serve → 升级 → 重启 serve；rebuild() 刷新菜单。"""
        if self.upgrading:
            return
        try:
            from .. import update as upd
        except Exception:
            return
        self.upgrading = True
        self.failed_hint = None
        rebuild()
        plan = upd.upgrade_plan()
        if plan is None:
            self.upgrading = False
            self.failed_hint = upd.manual_hint()
            rebuild()
            return
        if self.core_stop is not None:
            self.core_stop()
        ok, _output = upd.run_upgrade(plan["cmd"], on_line=lambda line: print(f"[upgrade] {line}", flush=True))
        self.upgrading = False
        self.upgraded = ok
        if not ok:
            self.failed_hint = "升级失败，详见 ~/.session-trail/tray.log"
        if self.core_start is not None:
            self.core_start()
        rebuild()

    # 由各后端注入的生命周期钩子
    core_stop = None
    core_start = None


def _restart_tray() -> None:
    """重启托盘进程使新版本完全生效（POSIX re-exec；Windows 分离重启）。"""
    import subprocess as _subprocess

    args = [sys.executable, *sys.argv]
    if os.name == "posix":
        os.execv(sys.executable, args)
    else:
        flags = getattr(_subprocess, "DETACHED_PROCESS", 0) | getattr(_subprocess, "CREATE_NEW_PROCESS_GROUP", 0)
        _subprocess.Popen(args, creationflags=flags)
        raise SystemExit(0)


class TrailCore:
    """平台无关的服务子进程管理器；不含任何 GUI 依赖。

    状态机：stopped → starting → running → (crash) → starting …
    异常退出按 restart_delay×次数 退避自动重启，超过 max_restarts 后停在
    crashed 等待用户手动启动；用户主动停止（stop）永不自动重启。
    """

    def __init__(
        self,
        executable: str | None = None,
        on_event=None,
        *,
        max_restarts: int = 5,
        restart_delay: float = 3.0,
        stability_seconds: float = 300.0,
    ) -> None:
        # serve 的拉起命令不依赖 PATH：executable 未显式给出（或给出的路径
        # 无效）时，退到 [sys.executable, -m, session_trail]——托盘进程自己能
        # 跑，serve 就能跑（重执行场景的 PYTHONPATH 会被子进程继承）。
        self.executable = executable
        if self.executable is not None and not _looks_executable(self.executable):
            self.executable = None
        self._env_bin = os.environ.get("SESSION_TRAIL_BIN")
        if self._env_bin is not None and not _looks_executable(self._env_bin):
            self._env_bin = None
        self.on_event = on_event or (lambda event: None)
        self.max_restarts = max_restarts
        self.restart_delay = restart_delay
        # 崩溃前若已稳定运行超过该时长，重启计数重新开始（长期稳定运行的服务
        # 偶发一次崩溃总能获得新的重试机会；启动即崩的 flapper 会被累计放弃）。
        self.stability_seconds = stability_seconds
        self.state = "stopped"  # stopped | starting | running | crashed
        self.url: str | None = None
        self.port: int | None = None
        self.key: str | None = None
        self.process: subprocess.Popen | None = None
        self._user_stop = False
        self._restarts = 0
        self._spawned_at = 0.0
        self._lock = threading.Lock()

    @property
    def available(self) -> bool:
        return True  # 至少有 [sys.executable, -m session_trail] 兜底

    def _serve_command(self) -> list[str]:
        for candidate in (self.executable, self._env_bin):
            if candidate and _looks_executable(candidate):
                return [candidate, "serve", "--no-browser"]
        return [sys.executable, "-m", "session_trail", "serve", "--no-browser"]

    def start(self, *, reset_attempts: bool = True) -> bool:
        with self._lock:
            if self.process is not None and self.process.poll() is None:
                return True
            if not self.available:
                self.state = "stopped"
                self._emit({"event": "unavailable"})
                return False
            self._user_stop = False
            if reset_attempts:
                self._restarts = 0
            self.state = "starting"
            self.url = self.port = self.key = None
            self._spawned_at = time.monotonic()
            self.process = subprocess.Popen(
                self._serve_command(),
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                bufsize=1,
            )
            threading.Thread(
                target=self._pump, args=(self.process,), name="tray-pump", daemon=True
            ).start()
        self._emit({"event": "starting"})
        return True

    def stop(self) -> None:
        with self._lock:
            self._user_stop = True
            proc = self.process
            self.process = None  # 立即摘除：随后的 start() 必定拉起新进程
        if proc is None:
            if self.state != "stopped":
                self.state = "stopped"
                self._emit({"event": "stopped"})
            return
        self.state = "stopped"
        self.url = self.port = self.key = None
        try:
            proc.send_signal(signal.SIGINT)  # serve 以 KeyboardInterrupt 优雅停机
        except ProcessLookupError:
            pass
        threading.Timer(8.0, self._force_kill, args=(proc,)).start()
        self._emit({"event": "stopped"})

    def refresh(self) -> tuple[bool, str]:
        """触发一次手动刷新；在调用方线程执行（可能耗时一次全扫描）。"""
        with self._lock:
            base = f"http://127.0.0.1:{self.port}" if self.port else None
            key = self.key
        if not base or not key:
            return False, "服务未运行"
        request = urllib.request.Request(
            base + "/api/refresh",
            data=b"{}",
            method="POST",
            headers={
                "X-Session-Trail-Key": key,
                "Origin": base,
                "Content-Type": "application/json",
            },
        )
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                return response.status == 200, f"HTTP {response.status}"
        except urllib.error.HTTPError as error:
            return False, f"HTTP {error.code}"
        except Exception as error:  # 脱敏：只带异常类型名
            return False, type(error).__name__

    # -- 内部 ---------------------------------------------------------------

    def _emit(self, event: dict) -> None:
        emit(event)
        try:
            self.on_event(event)
        except Exception:
            pass

    def _pump(self, proc: subprocess.Popen) -> None:
        assert proc.stdout is not None
        for line in proc.stdout:
            match = URL_RE.match(line.strip())
            if match is None:
                continue
            with self._lock:
                if self.process is not proc:
                    break  # 进程已被替换，旧 URL 不入库
                self.port = int(match.group(1))
                self.key = match.group(2)
                self.url = match.group(0)
                self.state = "running"
            self._emit({"event": "running", "url": self.url, "port": self.port})
        code = proc.wait()
        with self._lock:
            if self.process is not proc:
                return  # 旧进程已被新进程替代，静默退场
            self.process = None
            self.url = self.port = self.key = None
            if self._user_stop:
                self.state = "stopped"
                self._emit({"event": "stopped"})
                return
            stable_run = time.monotonic() - self._spawned_at >= self.stability_seconds
            self._restarts = 1 if stable_run else self._restarts + 1
            if self._restarts > self.max_restarts:
                self.state = "crashed"
                self._emit({"event": "gave-up", "attempts": self.max_restarts})
                return
            delay = self.restart_delay * self._restarts
            attempt = self._restarts
            self.state = "starting"  # 退避等待期，UI 显示"启动中…"
        self._emit({"event": "exited", "code": code, "attempt": attempt, "restart_in": round(delay, 2)})
        timer = threading.Timer(delay, self._restart)
        timer.daemon = True
        timer.start()

    def _restart(self) -> None:
        with self._lock:
            if self._user_stop:
                return
        self.start(reset_attempts=False)

    @staticmethod
    def _force_kill(proc: subprocess.Popen) -> None:
        if proc.poll() is None:
            try:
                proc.kill()
            except ProcessLookupError:
                pass


# -- 桌面入口文件 -----------------------------------------------------------


def _desktop_session_present() -> bool:
    return bool(
        os.environ.get("DISPLAY")
        or os.environ.get("WAYLAND_DISPLAY")
        or os.environ.get("XDG_CURRENT_DESKTOP")
    )


def ensure_desktop_entry() -> None:
    """首次运行 tray 时自动注册应用菜单入口，并在路径变化后自愈刷新。

    pip 的 wheel 安装没有装后钩子，因此采用运行时自注册：仅在有桌面
    会话的环境执行，内容与当前渲染一致时跳过写入。开机自启已开启时
    同步刷新其 Exec 路径，避免包位置变化后自启失效。
    """
    if not _desktop_session_present():
        return
    executable = shutil.which("session-trail") or sys.argv[0]
    if not _looks_executable(executable):
        return
    entry = render_desktop_entry(resolve_cli_command(), ICON_PATH, extra_args=("--show",))
    try:
        if not APP_MENU_PATH.exists() or APP_MENU_PATH.read_text(encoding="utf-8") != entry:
            APP_MENU_PATH.parent.mkdir(parents=True, exist_ok=True)
            APP_MENU_PATH.write_text(entry, encoding="utf-8")
        if autostart_enabled():
            if AUTOSTART_PATH.read_text(encoding="utf-8") != entry:
                AUTOSTART_PATH.write_text(entry, encoding="utf-8")
    except OSError:
        pass  # 桌面注册失败不影响托盘本身；--install/--uninstall 仍可手动操作


def render_desktop_entry(command: list[str], icon: Path,
                         template: Path = DESKTOP_TEMPLATE,
                         extra_args: tuple[str, ...] = ()) -> str:
    # Deepin 的 app-launch-helper 会对「指向 Python 脚本」的 Exec 强制改用
    # /usr/bin/python3 执行（无视 shebang），venv 安装直接 ModuleNotFoundError。
    # 用 /bin/sh -c exec 包装：加载器看到 ELF 二进制就不再劫持，sh 按
    # shebang 正确执行。executable 路径内的单引号会破坏该包装（极少见），
    # 此时回退为直连形式。extra_args 必须放进 -c 脚本内部（拼在外面只
    # 会成为 sh 的 $0）。
    args_text = "".join(f" {arg}" for arg in extra_args)
    inner = " ".join(
        f"'{part}'" if "'" not in part else "\"" + part.replace('"', "'\\''") + "\""
        for part in command
    )
    exec_line = f'/bin/sh -c "exec {inner} tray{args_text}"'
    text = template.read_text(encoding="utf-8")
    return text.replace("@EXEC@", exec_line).replace("@ICON@", str(icon))


def autostart_enabled(target: Path = AUTOSTART_PATH) -> bool:
    return target.exists()


def set_autostart(enabled: bool, executable: str, icon: Path,
                  target: Path = AUTOSTART_PATH,
                  template: Path = DESKTOP_TEMPLATE) -> None:
    if sys.platform == "win32":
        # Windows：写 HKCU Run 键（注册表自启），无 desktop 文件概念
        import winreg
        key_path = WINRUN_KEY
        if enabled:
            key = winreg.CreateKey(winreg.HKEY_CURRENT_USER, key_path)
            winreg.SetValueEx(key, WINRUN_NAME, 0, winreg.REG_SZ,
                              f'"{executable}" tray')
            winreg.CloseKey(key)
        else:
            try:
                key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, key_path, 0,
                                     winreg.KEY_SET_VALUE)
                winreg.DeleteValue(key, WINRUN_NAME)
                winreg.CloseKey(key)
            except FileNotFoundError:
                pass
        return
    if enabled:
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(render_desktop_entry(resolve_cli_command(), icon, template), encoding="utf-8")
    elif target.exists():
        target.unlink()


class SingleInstance:
    """flock 单实例锁；进程退出时由内核自动释放。"""

    def __init__(self, path: Path = LOCK_PATH) -> None:
        self.path = Path(path)
        self._fd: int | None = None

    def acquire(self) -> bool:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self._fd = os.open(self.path, os.O_RDWR | os.O_CREAT, 0o600)
        try:
            _lock_fd(self._fd)
        except (BlockingIOError, OSError):
            os.close(self._fd)
            self._fd = None
            return False
        os.ftruncate(self._fd, 0)
        os.write(self._fd, f"{os.getpid()}\n".encode())
        return True

    def rewrite_pid(self) -> None:
        """守护化后由最终进程调用：锁文件里写自己的 pid。"""
        if self._fd is not None:
            os.ftruncate(self._fd, 0)
            os.lseek(self._fd, 0, os.SEEK_SET)  # ftruncate 不回卷写偏移，必须显式归零
            os.write(self._fd, f"{os.getpid()}\n".encode())

    def release(self) -> None:
        if self._fd is not None:
            try:
                _unlock_fd(self._fd)
            except OSError:
                pass
            os.close(self._fd)
            self._fd = None


# -- GTK 托盘与窗口 ---------------------------------------------------------


def _file_uri_to_path(uri: str) -> str | None:
    """file:// 地址 → 本机绝对路径；其他 scheme 或没有路径返回 None。"""
    parsed = urllib.parse.urlsplit(uri)
    if parsed.scheme != "file" or not parsed.path or parsed.netloc not in ("", "localhost"):
        return None
    return urllib.request.url2pathname(parsed.path)


def _bind_file_drop(view) -> None:
    """文件拖入桥：把 GTK 层拿到的本机文件路径经 JS 交给页面，并挡住拖拽引发的导航。

    WebKitGTK 的 drop 事件不给页面本机文件：dataTransfer.files 为空、uri-list
    被清空。这里在 drop 时把 file:// 列表交给 window.sessionTrailNativeDrop，
    页面按路径附件处理（与 ＋附件 的零拷贝引用一致）。页面据
    window.__sessionTrailNativeDnd 判断桥在不在：有桥就等路径，没有才去解析
    text/html 里的地址兜底。

    另外 WebKitGTK 在目标刚变化的那次更新只派发 dragenter，dragover 要等下一次
    移动事件；指针恰好停在新元素上就松手时页面收不到 drop，UI 进程会按默认行为
    直接导航到 file://（整个界面被文件内容替换）。这里把窗口钉在本机服务上：
    非 127.0.0.1 的导航一律忽略，附件照常由桥加上。
    """
    from gi.repository import GLib, WebKit2

    state = {"context": None, "paths": [], "reset": 0, "pending": False}

    def run_js(script: str) -> None:
        GLib.idle_add(lambda: view.evaluate_javascript(script, -1, None, None, None, None))

    def forward() -> None:
        paths, state["paths"], state["pending"] = state["paths"], [], False
        files = [path for path in paths if os.path.isfile(path)]
        folders = sum(1 for path in paths if os.path.isdir(path))
        payload = {"paths": files, "folders": folders}
        run_js(f"window.sessionTrailNativeDrop && window.sessionTrailNativeDrop({json.dumps(payload)})")

    def reset() -> bool:
        state["paths"], state["pending"], state["reset"], state["context"] = [], False, 0, None
        return False  # GLib.timeout_add 只跑一次

    def on_load_changed(_view, event) -> None:
        if event == WebKit2.LoadEvent.FINISHED:
            run_js("window.__sessionTrailNativeDnd = true;")

    def on_decide_policy(_view, decision, decision_type) -> bool:
        if decision_type != WebKit2.PolicyDecisionType.NAVIGATION_ACTION:
            return False
        target = urllib.parse.urlsplit(decision.get_request().get_uri() or "")
        local = target.scheme == "http" and target.hostname in ("127.0.0.1", "localhost", "::1")
        if local or target.scheme == "about":
            return False
        decision.ignore()
        return True

    def on_drag_motion(_view, context, _x, _y, _time) -> bool:
        if context is not state["context"]:  # 换了 context 就是一次新的拖拽
            state["context"], state["paths"], state["pending"] = context, [], False
        if state["reset"]:  # 离开后又回来了
            GLib.source_remove(state["reset"])
            state["reset"] = 0
        return False

    def on_drag_data_received(_view, context, _x, _y, selection, _info, _time) -> None:
        if context is not state["context"]:
            return
        uris = selection.get_uris() or []
        if not uris and selection.get_length():
            # 只给 x-special/gnome-copied-files 的来源：首行 copy/cut，之后每行一个地址
            lines = (selection.get_data() or b"").decode("utf-8", "replace").splitlines()
            uris = [line for line in lines[1:] if line]
        paths = [path for uri in uris if (path := _file_uri_to_path(uri))]
        if paths:
            state["paths"] = paths
        if state["pending"]:
            forward()

    def on_drag_drop(_view, context, _x, _y, time) -> bool:
        if context is not state["context"]:
            return False
        if state["paths"]:
            forward()
        else:  # motion 阶段没拿到数据：现在要一次，on_drag_data_received 里转发
            state["pending"] = True
            target = view.drag_dest_find_target(context, None)
            if target is not None:
                view.drag_get_data(context, target, time)
        # 页面可能收不到 drop（见上），高亮由这里兜底清掉；idles 按入队顺序跑，先清再加附件
        run_js("window.sessionTrailDragReset && window.sessionTrailDragReset()")
        return False  # 不接管：页面自己的 drop 流程照常走

    def on_drag_leave(_view, _context, _time) -> None:
        run_js("window.sessionTrailDragReset && window.sessionTrailDragReset()")
        if not state["reset"]:  # drop 前也会先来一次 leave，所以延迟清理而不是立刻清
            state["reset"] = GLib.timeout_add(120, reset)

    view.connect("load-changed", on_load_changed)
    view.connect("decide-policy", on_decide_policy)
    view.connect("drag-motion", on_drag_motion)
    view.connect("drag-data-received", on_drag_data_received)
    view.connect("drag-drop", on_drag_drop)
    view.connect("drag-leave", on_drag_leave)


def run_gtk(icon_path: Path, show: bool = False) -> int:
    # WebKit 的 DMABUF/GBM 渲染路径在无 DRM 权限的会话里分配缓冲失败
    # （KMS: DRM_IOCTL_MODE_CREATE_DUMB failed），窗口渲染一片空白。
    # 默认退到软件合成；用户可用同名环境变量显式覆盖。
    os.environ.setdefault("WEBKIT_DISABLE_DMABUF_RENDERER", "1")
    os.environ.setdefault("WEBKIT_DISABLE_COMPOSITING_MODE", "1")
    import gi

    gi.require_version("Gtk", "3.0")
    try:
        gi.require_version("WebKit2", "4.1")
    except ValueError:
        gi.require_version("WebKit2", "4.0")
    from gi.repository import GLib, Gtk
    from gi.repository import WebKit2

    from .sni import MenuSpec, SniTray

    class TrayApp:
        def __init__(self) -> None:
            self.core = TrailCore(on_event=lambda event: GLib.idle_add(self.on_event, event))
            self.tray = SniTray(tr("app.title"), tr("app.tooltip"), icon_path)
            self.tray.bind_activate(self.open_console)
            self.window: Gtk.Window | None = None
            self.view: WebKit2.WebView | None = None
            self.pending_open = False
            self.updates = UpdateState()
            self.updates.core_stop = lambda: self.core.stop() if self.core.available else None
            self.updates.core_start = lambda: self.core.start() if self.core.available and self.core.state == "stopped" else None
            self.update_menu()
            threading.Thread(target=self._update_check_loop, daemon=True).start()
            # 单实例显示请求轮询：desktop 图标第二次点击 → tray.show 文件
            GLib.timeout_add_seconds(2, self._poll_show_request)

        def _poll_show_request(self) -> bool:
            try:
                if SHOW_REQUEST_PATH.is_file():
                    SHOW_REQUEST_PATH.unlink()
                    GLib.idle_add(self.open_console)
            except OSError:
                pass
            return True  # 继续轮询

        def _update_check_loop(self) -> None:
            time.sleep(20.0)  # 避开启动网络争用
            self.updates.check(force=True)  # 启动即真查，不被旧缓存锁住
            GLib.idle_add(self.update_menu)
            while True:
                time.sleep(86400.0)
                self.updates.check()
                GLib.idle_add(self.update_menu)

        def check_update_now(self) -> None:
            self.updates.checking = True
            self.update_menu()
            threading.Thread(target=lambda: (
                self.updates.check(force=True),
                GLib.idle_add(self.update_menu),
            ), daemon=True).start()

        def run_upgrade(self) -> None:
            # 后台编排：停 serve → pip/pipx 升级 → 重启 serve；完成后菜单
            # 提供"重启托盘"。
            threading.Thread(target=lambda: self.updates.run(
                rebuild=lambda: GLib.idle_add(self.update_menu),
            ), daemon=True).start()

        def restart_tray(self) -> None:
            _restart_tray()

        # 托盘菜单（声明式，状态变化整体重建）--------------------------------
        def update_menu(self) -> None:
            core = self.core
            status_body = (
                tr("status.no_agent") if not core.available else
                tr("status.running", port=core.port) if core.state == "running" else
                tr("status.starting") if core.state == "starting" else
                tr("status.crashed", n=core.max_restarts) if core.state == "crashed" else
                tr("status.stopped")
            )
            status = tr("status.version", v=_current_version(), status=status_body)
            running = core.state == "running"
            service_live = core.process is not None
            items = [
                MenuSpec(tr("menu.quit"), action=self.quit),
                MenuSpec(status, enabled=False),
                MenuSpec(tr("menu.open"), enabled=running, action=self.open_console),
                MenuSpec(tr("menu.refresh"), enabled=running, action=self.refresh_now),
                MenuSpec(is_separator=True),
                MenuSpec(tr("menu.stop") if service_live else tr("menu.start"),
                         enabled=core.available, action=self.toggle_service),
                MenuSpec(tr("menu.autostart"), is_check=True, checked=autostart_enabled(),
                         action=self.toggle_autostart),
            ]
            # 应用内升级（PyPI）：有新版才出现；升级完成后提供重启托盘项。
            if self.updates.upgrading:
                items.append(MenuSpec(tr("menu.upgrading"), enabled=False))
            elif self.updates.upgraded:
                items.append(MenuSpec(tr("menu.restart_tray"), action=self.restart_tray))
            elif self.updates.has_update:
                items.append(MenuSpec(
                    tr("menu.upgrade").format(v=self.updates.latest),
                    action=self.run_upgrade,
                ))
            if self.updates.failed_hint:
                items.append(MenuSpec(self.updates.failed_hint, enabled=False))
            items.append(MenuSpec(tr("menu.about"), enabled=False))
            check_label = (
                tr("menu.checking")
                if self.updates.checking
                else tr("menu.up_to_date").format(v=self.updates.current or "?")
                if self.updates.checked and not self.updates.has_update
                else tr("menu.check_update")
            )
            items.append(MenuSpec(check_label,
                                  enabled=not self.updates.checking,
                                  action=self.check_update_now))
            items.append(MenuSpec(is_separator=True))
            items.append(MenuSpec(tr("menu.quit"), action=self.quit))
            self.tray.set_menu(items)

        # 状态事件 -----------------------------------------------------------
        def on_event(self, event: dict) -> bool:
            self.update_menu()
            if event.get("event") == "running":
                url = event["url"]
                if self.pending_open:
                    self.pending_open = False
                    self.show_window(url)
                elif self.window is not None and self.window.get_visible():
                    # 服务重启后 token 变化，窗口需要换到新地址
                    self.view.load_uri(url)
            return False  # GLib.idle_add 只跑一次

        # 动作 ---------------------------------------------------------------
        def open_console(self, *_args) -> None:
            if self.core.state == "running" and self.core.url:
                self.show_window(self.core.url)
            elif self.core.available:
                self.pending_open = True
                if self.core.state != "starting":
                    self.core.start()

        def show_window(self, url: str) -> None:
            if self.window is None:
                window = Gtk.Window(title=tr("app.title"))
                window.set_default_size(1280, 820)
                view = WebKit2.WebView()
                window.add(view)
                window.connect("delete-event", self.on_window_delete)
                window.show_all()
                self.window, self.view = window, view
                _bind_file_drop(view)
            self.view.load_uri(url)
            self.window.present()

        def on_window_delete(self, *_args) -> bool:
            self.window.hide()
            return True  # 阻止销毁，窗口保活

        def toggle_service(self, *_args) -> None:
            if self.core.process is not None:
                self.core.stop()
            else:
                self.core.start()

        def toggle_autostart(self, *_args) -> None:
            set_autostart(not autostart_enabled(), None, icon_path)
            self.update_menu()

        @staticmethod
        def _session_trail_bin() -> str:
            return shutil.which("session-trail") or sys.argv[0]

        def refresh_now(self, *_args) -> None:
            def worker() -> None:
                ok, _detail = self.core.refresh()
                GLib.idle_add(self.after_refresh, ok)

            threading.Thread(target=worker, name="tray-refresh", daemon=True).start()

        def after_refresh(self, ok: bool) -> bool:
            if ok and self.view is not None and self.window.get_visible():
                self.view.reload()
            return False

        def quit(self, *_args) -> None:
            # 清理路径任何一步挂死都不能阻拦退出：3 秒后强制终止兜底。
            threading.Timer(3.0, lambda: os._exit(0)).start()
            try:
                self.core.stop()
            except Exception:
                pass
            try:
                self.tray.close()
            except Exception:
                pass
            try:
                if self.window is not None:
                    self.window.destroy()
            except Exception:
                pass
            Gtk.main_quit()

    app = TrayApp()

    def on_unix_signal() -> bool:
        GLib.idle_add(app.quit)
        return False

    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGINT, on_unix_signal)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, on_unix_signal)

    app.core.start()  # 托盘启动即拉起服务
    if show:
        app.pending_open = True
    Gtk.main()
    return 0


def run_web(icon_path: Path, show: bool = False) -> int:
    """pystray（托盘）+ pywebview（内嵌窗口）后端（Windows/macOS）。"""
    try:
        import pystray
        import webview
        from PIL import Image
    except ImportError as error:
        print(
            tr("error.tray_extra") + "\n"
            '  pip install "session-trail[tray]"\n'
            + tr("error.original", error=error),
            file=sys.stderr,
        )
        return 1

    icon_image = Image.open(icon_path)

    class WebTrayApp:
        """与 Linux 版 TrayApp 同一套菜单/行为契约，pystray + pywebview 实现。"""

        def __init__(self) -> None:
            self.core = TrailCore(on_event=self._on_core_event)
            self.console_window = None
            self.pending_open = show
            self.updates = UpdateState()
            self.updates.core_stop = lambda: self.core.stop() if self.core.available else None
            self.updates.core_start = lambda: self.core.start() if self.core.available and self.core.state == "stopped" else None

            self.icon = pystray.Icon(
                "session-trail",
                icon_image,
                tr("app.title"),
                pystray.Menu(
                    pystray.MenuItem(tr("menu.quit"), self.quit),
                    pystray.MenuItem(self._status_text, None, enabled=False),
                    pystray.MenuItem(tr("menu.open"), self.open_console,
                                     enabled=lambda *a: self.core.state == "running"),
                    pystray.MenuItem(tr("menu.refresh"), self.refresh_now,
                                     enabled=lambda *a: self.core.state == "running"),
                    pystray.Menu.SEPARATOR,
                    pystray.MenuItem(self._service_text, self.toggle_service,
                                     enabled=lambda *a: self.core.available),
                    pystray.MenuItem(tr("menu.autostart"), self.toggle_autostart,
                                     checked=lambda *a: autostart_enabled()),
                    pystray.Menu.SEPARATOR,
                    pystray.MenuItem(tr("menu.about"), None, enabled=False),
                    pystray.MenuItem(lambda *a: tr("menu.upgrading") if self.updates.upgrading
                                     else tr("menu.upgrade").format(v=self.updates.latest or ""),
                                     self.run_upgrade,
                                     visible=lambda *a: (self.updates.has_update and not self.updates.upgrading and not self.updates.upgraded),
                                     enabled=lambda *a: not self.updates.upgrading),
                    pystray.MenuItem(tr("menu.restart_tray"), self.restart_tray,
                                     visible=lambda *a: self.updates.upgraded),
                    pystray.MenuItem(lambda *a: self.updates.failed_hint or "",
                                     None, enabled=False,
                                     visible=lambda *a: bool(self.updates.failed_hint)),
                    pystray.MenuItem(
                        lambda *a: (
                            tr("menu.checking")
                            if self.updates.checking
                            else tr("menu.up_to_date").format(v=self.updates.current or "?")
                            if self.updates.checked and not self.updates.has_update
                            else tr("menu.check_update")
                        ),
                        self.check_update_now,
                        enabled=lambda *a: not self.updates.checking,
                    ),
                    pystray.Menu.SEPARATOR,
                ),
            )
            threading.Thread(target=self._update_check_loop, daemon=True).start()
            threading.Thread(target=self._show_request_loop, daemon=True).start()

        def _show_request_loop(self) -> None:
            """desktop 图标第二次点击 → tray.show 文件 → 打开控制台窗口。"""
            while True:
                time.sleep(2.0)
                try:
                    if SHOW_REQUEST_PATH.is_file():
                        SHOW_REQUEST_PATH.unlink()
                        self.open_console()
                except OSError:
                    pass

        def _update_check_loop(self) -> None:
            time.sleep(20.0)
            self.updates.check(force=True)
            while True:
                time.sleep(86400.0)
                self.updates.check()

        def check_update_now(self, *args) -> None:
            threading.Thread(target=lambda: self.updates.check(force=True), daemon=True).start()

        def run_upgrade(self, *args) -> None:
            threading.Thread(target=lambda: self.updates.run(rebuild=lambda: None), daemon=True).start()

        def restart_tray(self, *args) -> None:
            _restart_tray()

        def finished(self) -> bool:
            return self.updates.upgraded

        # -- pystray 动态文案（菜单打开时求值）--------------------------------
        def _status_text(self, icon, item):
            core = self.core
            if not core.available:
                status_body = tr("status.no_agent")
            elif core.state == "running":
                status_body = tr("status.running", port=core.port)
            elif core.state == "starting":
                status_body = tr("status.starting")
            elif core.state == "crashed":
                status_body = tr("status.crashed", n=core.max_restarts)
            else:
                status_body = tr("status.stopped")
            return tr("status.version", v=_current_version(), status=status_body)

        def _service_text(self, icon, item):
            return tr("menu.stop") if self.core.process is not None else tr("menu.start")

        # -- 动作 -------------------------------------------------------------
        def open_console(self, *args):
            if self.core.state == "running" and self.core.url:
                self.show_window(self.core.url)
            elif self.core.available:
                self.pending_open = True
                if self.core.state != "starting":
                    self.core.start()

        def show_window(self, url):
            if self.console_window is None:
                self.console_window = webview.create_window(
                    tr("app.title"), url=url, width=1280, height=820)
                self.console_window.events.closed += self._console_closed
            else:
                self.console_window.load_url(url)
            self.console_window.show()

        def _console_closed(self):
            self.console_window = None

        def toggle_service(self, *args):
            if self.core.process is not None:
                self.core.stop()
            else:
                self.core.start()

        def toggle_autostart(self, *args):
            set_autostart(not autostart_enabled(), None, icon_path)

        def refresh_now(self, *args):
            def worker():
                self.core.refresh()
                if self.core.state == "running" and self.console_window is not None:
                    try:
                        self.console_window.load_url(self.core.url)
                    except Exception:
                        pass
            threading.Thread(target=worker, name="tray-refresh", daemon=True).start()

        def quit(self, *args):
            self.core.stop()
            try:
                self.icon.stop()
            except Exception:
                pass
            for window in list(webview.windows):
                try:
                    window.destroy()
                except Exception:
                    pass
            threading.Timer(2.0, lambda: os._exit(0)).start()  # 循环卡死的兜底

        @staticmethod
        def _session_trail_bin() -> str:
            return shutil.which("session-trail") or sys.argv[0]

        # -- 核心事件（子线程触发；pywebview 的窗口操作内部自带跨线程代理）------
        def _on_core_event(self, event):
            if event.get("event") != "running":
                return
            url = event["url"]
            if self.pending_open:
                self.pending_open = False
                try:
                    self.show_window(url)
                except Exception:
                    pass
            elif self.console_window is not None:
                try:
                    self.console_window.load_url(url)
                except Exception:
                    pass

    app = WebTrayApp()
    app.core.start()  # 托盘启动即拉起服务
    if show:
        app.pending_open = True
    webview.start()
    return 0


# -- 入口 --------------------------------------------------------------------


def _daemonize(log_path: Path) -> bool:
    """双 fork 脱离终端；返回 False 表示当前在父进程（调用方应立即退出）。

    守护进程的 stdout/stderr 追加到日志文件，stdin 接到 /dev/null。
    单实例锁的 fd 随 fork 继承，由守护进程继续持有。
    """
    if os.fork() > 0:
        return False
    os.setsid()
    if os.fork() > 0:
        os._exit(0)
    log_fd = os.open(log_path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
    null_fd = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null_fd, 0)
    os.dup2(log_fd, 1)
    os.dup2(log_fd, 2)
    for fd in (log_fd, null_fd):
        if fd > 2:
            os.close(fd)
    return True


def _reexec_with_system_python(argv: list[str], guard: "SingleInstance | None" = None) -> int | None:
    """当前解释器缺 GI 绑定时，改用带 gi 的系统 Python 重执行自己。

    通过 PYTHONPATH 把包所在目录传给目标解释器（对 pip 正常安装和
    editable 源码布局都成立）；SESSION_TRAIL_TRAY_REEXEC 防止重执行环。
    """
    if os.environ.get("SESSION_TRAIL_TRAY_REEXEC"):
        return None
    candidates = ["/usr/bin/python3", "/usr/local/bin/python3", shutil.which("python3")]
    # 包含 session_trail 包的目录（site-packages 或 editable 的 src/）
    import session_trail
    package_root = str(Path(session_trail.__file__).resolve().parents[1])
    seen = set()
    for candidate in candidates:
        if not candidate or candidate in seen or not Path(candidate).is_file():
            continue
        seen.add(candidate)
        probe = subprocess.run(
            [candidate, "-c", "import gi"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        if probe.returncode != 0:
            continue
        env = dict(os.environ)
        env["SESSION_TRAIL_TRAY_REEXEC"] = "1"
        # 记住重执行前真正的安装环境解释器与启动器，避免自升级误把借壳的
        # 系统 Python 当作升级目标。
        if sys.executable:
            env.setdefault("SESSION_TRAIL_ORIGIN_PYTHON", sys.executable)
        origin_argv0 = Path(sys.argv[0]) if sys.argv and sys.argv[0] else None
        if origin_argv0 is not None and origin_argv0.name.startswith("session-trail") and origin_argv0.is_file():
            env.setdefault("SESSION_TRAIL_ORIGIN_BIN", os.path.abspath(str(origin_argv0)))
        existing = env.get("PYTHONPATH", "")
        env["PYTHONPATH"] = (
            package_root + os.pathsep + existing if existing else package_root
        )
        if guard is not None:
            guard.release()  # 父进程缺 gi 不运行 GUI，锁必须让给重执行的子进程
        emit({"event": "tray_reexec", "python": candidate})
        # argv 不含子命令词（cli 层已剥离），重执行时补回
        return subprocess.call([candidate, "-m", "session_trail", "tray", *argv], env=env)
    return None


def main(argv: list[str] | None = None) -> int:
    # 桌面启动 PATH 补全：serve 子进程与托盘自身的探测共享
    from ..pathenv import augment_process_path

    augment_process_path()
    # pythonw（无控制台）下 stdout/stderr 是 None，print 会炸——接到日志文件
    if sys.stdout is None:
        sys.stdout = open(LOG_PATH, "a", encoding="utf-8", errors="replace")
    if sys.stderr is None:
        sys.stderr = open(LOG_PATH, "a", encoding="utf-8", errors="replace")
    replay = list(argv) if argv is not None else sys.argv[1:]
    parser = argparse.ArgumentParser(prog="session-trail tray", description=f"{tr('app.title')} tray")
    parser.add_argument("--install", action="store_true", help="写入应用菜单入口")
    parser.add_argument("--uninstall", action="store_true", help="移除应用菜单入口与开机自启")
    parser.add_argument("--show", action="store_true", help="启动时同时打开控制台窗口")
    parser.add_argument("--foreground", action="store_true", help="前台运行（默认脱离终端后台运行，日志见 ~/.session-trail/tray.log）")
    args = parser.parse_args(argv)

    if args.uninstall:
        for target in (APP_MENU_PATH, AUTOSTART_PATH):
            if target.exists():
                target.unlink()
                print(tr("install.removed", path=target))
        return 0
    if args.install:
        APP_MENU_PATH.parent.mkdir(parents=True, exist_ok=True)
        executable = shutil.which("session-trail") or sys.argv[0]
        APP_MENU_PATH.write_text(
            render_desktop_entry(resolve_cli_command(), ICON_PATH, extra_args=("--show",)),
            encoding="utf-8",
        )
        print(tr("install.done", path=APP_MENU_PATH))
        return 0

    if not ICON_PATH.is_file():
        print(tr("error.no_icon", path=ICON_PATH), file=sys.stderr)
        return 1
    if sys.platform == "win32" and not args.foreground:
        # Windows 后台运行：用 pythonw 重启自己（无控制台窗口），父进程立即退出
        pre = SingleInstance()
        if not pre.acquire():
            print(tr("error.already_running"), flush=True)
            return 0
        pre.release()  # 锁让给 pythonw 子进程
        pythonw = Path(sys.executable).with_name("pythonw.exe")
        if pythonw.is_file():
            DETACHED_PROCESS, CREATE_NO_WINDOW = 0x00000008, 0x08000000
            subprocess.Popen(
                [str(pythonw), "-m", "session_trail", "tray", *replay, "--foreground"],
                creationflags=DETACHED_PROCESS | CREATE_NO_WINDOW, close_fds=True,
            )
            return 0
        # 没有 pythonw → 前台运行
    ensure_desktop_entry()
    # 锁在前台获取：重复启动时提示直接出现在用户终端；fd 由守护进程继承
    guard = SingleInstance()
    if not guard.acquire():
        # 托盘已在运行：desktop 图标带 --show 点击时把"打开窗口"转发给
        # 运行中的实例（写请求文件），而不是无声退出。
        if args.show and request_show_in_running_instance():
            return 0
        print(tr("error.already_running"), flush=True)
        return 0
    if not args.foreground and not _daemonize(LOG_PATH):
        return 0  # 父进程：立即把终端还给用户；托盘在后台继续
    guard.rewrite_pid()  # 锁文件写守护进程的 pid，kill $(cat 锁文件) 才有效
    if sys.platform == "linux":
        try:
            return run_gtk(ICON_PATH, show=args.show)
        except (ImportError, ValueError) as error:
            code = _reexec_with_system_python(replay, guard)
            if code is not None:
                return code
            print(
                tr("error.no_gi") + "\n"
                "  Debian/Ubuntu/deepin: sudo apt install python3-gi "
                "gir1.2-webkit2-4.1\n"
                + tr("error.original", error=error),
                file=sys.stderr,
            )
            return 1
    try:
        return run_web(ICON_PATH, show=args.show)
    except (ImportError, ValueError) as error:
        print(
            tr("error.tray_extra") + "\n"
            "  pip install \"session-trail[tray]\"\n"
            + tr("error.original", error=error),
            file=sys.stderr,
        )
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

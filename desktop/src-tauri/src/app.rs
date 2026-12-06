//! GUI 组装：窗口加载内嵌后端的回环 URL，SNI 托盘常驻，关窗即隐藏。

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::runtime::Runtime;
#[cfg(target_os = "linux")] // SNI 托盘：Linux 专属
use crate::tray_sni::{self, MenuItem, MenuKind};

/// 托盘菜单动作 id（dbusmenu item id，root=0 不可用）——Linux SNI 托盘专属
#[cfg(target_os = "linux")]
const ACTION_OPEN_CONSOLE: i32 = 1;
#[cfg(target_os = "linux")]
const ACTION_REFRESH: i32 = 2;
#[cfg(target_os = "linux")]
const ACTION_AUTOSTART: i32 = 3;
#[cfg(target_os = "linux")]
const ACTION_ABOUT: i32 = 4;
#[cfg(target_os = "linux")]
const ACTION_QUIT: i32 = 5;
#[cfg(target_os = "linux")]
const ACTION_STATUS_ROW: i32 = 6;
#[cfg(target_os = "linux")]
const ACTION_CHECK_UPDATE: i32 = 7;

/// 应用内共享：入口 URL + 后端运行时（单实例唤窗 / 菜单动作使用）
struct Shared {
    url: Mutex<Option<String>>,
    runtime: Arc<Runtime>,
}

pub fn run_gui() {
    set_webkit_env_defaults();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // 二次启动：把运行中实例的窗口拉起来
            show_main_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                bootstrap(handle).await;
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // 关窗即隐藏：控制台窗口不退出应用（托盘菜单「退出」才真正退出）
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
            // Tauri 原生 drag-drop → 前端 sessionTrailNativeDrop 钩子
            // （WebKitGTK drop 事件 files 为空——Python 桥的教训）
            if let WindowEvent::DragDrop(drag_drop) = event {
                handle_drag_drop(window.app_handle(), drag_drop);
            }
        })
        .run(tauri::generate_context!())
        .expect("tauri 应用运行失败");
}

fn set_webkit_env_defaults() {
    // WebKitGTK 软件渲染兜底：无 DRM 权限会话（Deepin 等）防白窗。
    // 与 Python 托盘的默认值一致；用户显式设置过则尊重。
    for key in [
        "WEBKIT_DISABLE_DMABUF_RENDERER",
        "WEBKIT_DISABLE_COMPOSITING_MODE",
    ] {
        if std::env::var_os(key).is_none() {
            std::env::set_var(key, "1");
        }
    }
}

async fn bootstrap(handle: AppHandle) {
    // 0) 文件日志（GUI 失败也要留痕：~/.session-trail/desktop.log）
    let verbose = std::env::var("SESSION_TRAIL_VERBOSE")
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    crate::logging::init(None, verbose);
    // 1) 后端运行时（含首次扫描）在专用线程组装，避免阻塞主线程
    let built = tauri::async_runtime::spawn_blocking(|| {
        crate::server::build_runtime(None, None, true, true, true)
    })
    .await;
    let runtime = match built {
        Ok(Ok(runtime)) => Arc::new(runtime),
        Ok(Err(error)) => {
            eprintln!("[runtime] {error}");
            crate::logging::error(&format!("gui runtime build failed: {error}"));
            return;
        }
        Err(error) => {
            eprintln!("[runtime] join: {error}");
            crate::logging::error(&format!("gui runtime join failed: {error}"));
            return;
        }
    };
    // GUI 启动时后台强制刷新一次更新检查（绕过一天缓存），失败静默
    if let Some(data_dir) = runtime.data_dir.clone() {
        crate::update::refresh_update_cache_background(data_dir);
    }
    handle.manage(Shared {
        url: Mutex::new(None),
        runtime: runtime.clone(),
    });

    // 2) 内嵌后端 → 带 key + locale 的入口 URL
    let url = match crate::server::start_server(0, runtime.clone()).await {
        Ok(url) => url,
        Err(error) => {
            eprintln!("[server] {error}");
            crate::logging::error(&format!("gui server failed: {error}"));
            return;
        }
    };
    let localized = format!(
        "{url}&lang={}",
        detect_locale().to_string_lossy()
    );
    if let Some(shared) = handle.try_state::<Shared>() {
        *shared.url.lock().unwrap() = Some(localized.clone());
    }
    if let Err(error) = open_main_window(&handle, &localized) {
        eprintln!("[window] {error}");
    }

    // 3) 托盘：Linux 走自绘 SNI（Deepin 23 兼容）；win/mac 走 Tauri 原生托盘
    #[cfg(target_os = "linux")]
    {
        let (action_tx, action_rx) = std::sync::mpsc::channel::<i32>();
        let icon_bytes = include_bytes!("../icons/icon.png").as_slice();
        match tray_sni::start(
            "Agent 足迹".to_string(),
            "跨 Agent 的工作足迹时间线".to_string(),
            format!("v{} · 启动中…", env!("CARGO_PKG_VERSION")),
            icon_bytes,
            action_tx,
        )
        .await
        {
            Ok(tray) => {
                let autostart_on = autostart_enabled(&handle);
                let locale = detect_locale().to_string_lossy().into_owned();
                let _ = tray
                    .set_menu(tray_menu(
                        format!(
                            "v{} · {}",
                            env!("CARGO_PKG_VERSION"),
                            tray_text(&locale, "starting", "启动中…", "Starting…")
                        ),
                        autostart_on,
                        &locale,
                    ))
                    .await;
                // 服务已就绪：状态行换成运行中（触发面板 AboutToShow 重拉）
                let port = runtime_url_port(&localized);
                let _ = tray
                    .set_menu(tray_menu(
                        format!(
                            "v{} · {} 127.0.0.1:{}",
                            env!("CARGO_PKG_VERSION"),
                            tray_text(&locale, "running", "运行中", "Running"),
                            port
                        ),
                        autostart_on,
                        &locale,
                    ))
                    .await;
                crate::logging::info(&format!("tray ready: running on 127.0.0.1:{port}"));
                spawn_action_loop(handle.clone(), tray, action_rx);
            }
            Err(error) => eprintln!("[tray] {error}"),
        }
    }

    #[cfg(not(target_os = "linux"))]
    setup_native_tray(&handle);
}

/// 托盘菜单文案（SESSION_TRAIL_LANG/LC_ALL/LANG → zh/en，与前端 i18n 契约一致）
#[cfg(target_os = "linux")]
fn tray_text(locale: &str, key: &str, zh: &str, en: &str) -> String {
    let _ = key;
    if locale.starts_with("zh") { zh.to_string() } else { en.to_string() }
}

/// 托盘菜单构建（状态行 + 动作项；两处调用去重）
#[cfg(target_os = "linux")]
fn tray_menu(status: String, autostart_on: bool, locale: &str) -> Vec<MenuItem> {
    let sep = |id: i32| MenuItem {
        id,
        label: String::new(),
        kind: MenuKind::Separator,
        enabled: false,
        checked: None,
    };
    let item = |id: i32, label: String, enabled: bool, checked: Option<bool>| MenuItem {
        id,
        label,
        kind: MenuKind::Standard,
        enabled,
        checked,
    };
    vec![
        item(ACTION_STATUS_ROW, status, false, None),
        item(
            ACTION_OPEN_CONSOLE,
            tray_text(locale, "open", "打开控制台", "Open console"),
            true,
            None,
        ),
        item(
            ACTION_REFRESH,
            tray_text(locale, "refresh", "立即刷新", "Refresh now"),
            true,
            None,
        ),
        item(
            ACTION_CHECK_UPDATE,
            tray_text(locale, "check", "检查更新", "Check updates"),
            true,
            None,
        ),
        sep(0),
        item(
            ACTION_AUTOSTART,
            tray_text(locale, "autostart", "开机自启", "Launch at login"),
            true,
            Some(autostart_on),
        ),
        sep(0),
        item(
            ACTION_ABOUT,
            format!(
                "{} (v{})",
                tray_text(locale, "about", "关于 session-trail", "About session-trail"),
                env!("CARGO_PKG_VERSION")
            ),
            false,
            None,
        ),
        sep(0),
        item(ACTION_QUIT, tray_text(locale, "quit", "退出", "Quit"), true, None),
    ]
}

#[cfg(target_os = "linux")]
fn spawn_action_loop(handle: AppHandle, tray: tray_sni::TrayHandle, action_rx: std::sync::mpsc::Receiver<i32>) {
    std::thread::Builder::new()
        .name("tray-actions".to_string())
        .spawn(move || {
            while let Ok(action) = action_rx.recv() {
                match action {
                    ACTION_OPEN_CONSOLE => show_main_window(&handle),
                    ACTION_REFRESH => {
                        let shared = handle.try_state::<Shared>();
                        if let Some(shared) = shared {
                            let runtime = shared.runtime.clone();
                            let _ = tauri::async_runtime::block_on(
                                tauri::async_runtime::spawn_blocking(move || runtime.refresh()),
                            );
                        }
                        // 刷新后让页面重拉数据（换地址 = reload）
                        if let Some(shared) = handle.try_state::<Shared>() {
                            if let Some(url) = shared.url.lock().unwrap().clone() {
                                if let Some(window) = handle.get_webview_window("main") {
                                    let _ = window.navigate(url.parse().unwrap());
                                }
                            }
                        }
                    }
                    ACTION_AUTOSTART => {
                        let enabled = toggle_autostart(&handle);
                        let _ = tauri::async_runtime::block_on(tray.refresh_autostart(enabled));
                    }
                    ACTION_CHECK_UPDATE => {
                        // 真查 GitHub Releases（绕缓存），结果写回托盘状态行。
                        // 同步执行：与「立即刷新」的 block_on 语义一致，网络超时有界。
                        let data_dir = handle
                            .try_state::<Shared>()
                            .and_then(|shared| shared.runtime.data_dir.clone());
                        let current = crate::update::current_version();
                        let latest = data_dir
                            .as_deref()
                            .and_then(|dir| crate::update::latest_version(dir, true));
                        let locale = detect_locale().to_string_lossy().into_owned();
                        let status = match latest.as_deref() {
                            Some(v) if crate::update::has_update(&current, Some(v)) => format!(
                                "v{current} · {}",
                                tray_text(&locale, "update_found", "发现新版本，请到 Releases 下载", "New version available on Releases")
                            ),
                            _ => format!(
                                "v{current} · {}",
                                tray_text(&locale, "up_to_date", "已是最新", "Up to date")
                            ),
                        };
                        let autostart_on = autostart_enabled(&handle);
                        let _ = tauri::async_runtime::block_on(
                            tray.set_menu(tray_menu(status, autostart_on, &locale)),
                        );
                    }
                    ACTION_QUIT => {
                        handle.exit(0);
                    }
                    _ => {}
                }
            }
        })
        .expect("spawn tray action loop");
}

#[cfg(target_os = "linux")]
fn autostart_enabled(handle: &AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    handle.autolaunch().is_enabled().unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn toggle_autostart(handle: &AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    let autolaunch = handle.autolaunch();
    if autolaunch.is_enabled().unwrap_or(false) {
        let _ = autolaunch.disable();
    } else {
        let _ = autolaunch.enable();
    }
    autolaunch.is_enabled().unwrap_or(false)
}

/// 非 Linux 平台的原生托盘（Tauri tray-icon）：打开控制台 / 退出。
/// 真机（Windows 托盘 / macOS 菜单栏）行为待验证——CI 只验证编译与打包。
#[cfg(not(target_os = "linux"))]
fn setup_native_tray(handle: &tauri::AppHandle) {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;
    let open = MenuItem::with_id(handle, "open", "Open console", true, None::<&str>)
        .expect("tray menu item");
    let refresh = MenuItem::with_id(handle, "refresh", "Refresh", true, None::<&str>)
        .expect("tray menu item");
    let quit = MenuItem::with_id(handle, "quit", "Quit", true, None::<&str>)
        .expect("tray menu item");
    let menu = Menu::with_items(handle, &[&open, &refresh, &quit]).expect("tray menu");
    let _ = TrayIconBuilder::with_id("main-tray")
        .icon(
            handle
                .default_window_icon()
                .cloned()
                .expect("default window icon"),
        )
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "refresh" => {
                if let Some(shared) = app.try_state::<Shared>() {
                    shared.runtime.refresh();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(handle)
        .expect("build tray");
}

fn runtime_url_port(url: &str) -> String {
    url.split("//")
        .nth(1)
        .and_then(|rest| rest.split("/").next())
        .and_then(|host| host.split(":").nth(1))
        .unwrap_or("?")
        .to_string()
}

/// LC_ALL/LANG/SESSION_TRAIL_LANG → zh-CN / en（i18n.js 的 ?lang= 契约）
fn detect_locale() -> std::ffi::OsString {
    let mut names = vec![std::ffi::OsString::from("SESSION_TRAIL_LANG"), std::ffi::OsString::from("LC_ALL"), std::ffi::OsString::from("LANG")];
    for name in names.drain(..) {
        if let Ok(value) = std::env::var(&name) {
            if !value.is_empty() {
                return std::ffi::OsString::from(if value.to_lowercase().starts_with("zh") {
                    "zh-CN"
                } else {
                    "en"
                });
            }
        }
    }
    std::ffi::OsString::from("zh-CN")
}

/// Tauri 原生 drag-drop → 前端 sessionTrailNativeDrop 钩子
/// （WebKitGTK drop 事件不给本机文件——Python GTK→JS 桥的等价替代）
fn handle_drag_drop(handle: &tauri::AppHandle, drag_drop: &tauri::DragDropEvent) {
    use tauri::DragDropEvent;
    let Some(webview) = handle.get_webview_window("main") else {
        return;
    };
    match drag_drop {
        DragDropEvent::Drop { paths, .. } => {
            let items: Vec<String> = paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            let folders: Vec<String> = paths
                .iter()
                .filter(|path| path.is_dir())
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            let data = serde_json::json!({"paths": items, "folders": folders});
            let script = format!(
                "window.sessionTrailNativeDrop && window.sessionTrailNativeDrop({});",
                serde_json::to_string(&data).unwrap_or_default()
            );
            let _ = webview.eval(&script);
        }
        DragDropEvent::Leave => {
            let _ = webview.eval("window.sessionTrailDragReset && window.sessionTrailDragReset();");
        }
        _ => {}
    }
}

pub fn show_main_window(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    // 窗口尚未创建（后端还在启动）：bootstrap 完成后会自动打开
    if let Some(shared) = handle.try_state::<Shared>() {
        if let Some(url) = shared.url.lock().unwrap().clone() {
            let _ = open_main_window(handle, &url);
        }
    }
}

fn open_main_window(handle: &AppHandle, url: &str) -> tauri::Result<()> {
    let parsed: tauri::Url = url.parse().expect("loopback url");
    if let Some(existing) = handle.get_webview_window("main") {
        // 服务重启导致 key 轮换 → 已有窗口换地址（对齐 Python 托盘行为）
        let _ = existing.show();
        let _ = existing.set_focus();
        let _ = existing.navigate(parsed.clone());
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(handle, "main", WebviewUrl::External(parsed))
        .title("Agent 足迹")
        .inner_size(1280.0, 820.0)
        .initialization_script("window.__sessionTrailNativeDnd = true;")
        .on_navigation(|url| {
            // 导航守卫：仅放行回环地址与 about（对齐 Python decide-policy）
            let host = url.host_str().unwrap_or("");
            matches!(host, "127.0.0.1" | "localhost" | "::1") || url.scheme() == "about"
        })
        .build()?;
    let _ = window.set_focus();
    Ok(())
}

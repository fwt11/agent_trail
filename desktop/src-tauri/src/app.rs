//! GUI 组装：窗口加载内嵌后端的回环 URL，SNI 托盘常驻，关窗即隐藏。

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::runtime::Runtime;
use crate::tray_sni::{self, MenuItem, MenuKind};

/// 托盘菜单动作 id（dbusmenu item id，root=0 不可用）
const ACTION_OPEN_CONSOLE: i32 = 1;
const ACTION_REFRESH: i32 = 2;
const ACTION_AUTOSTART: i32 = 3;
const ACTION_ABOUT: i32 = 4;
const ACTION_QUIT: i32 = 5;
const ACTION_STATUS_ROW: i32 = 6;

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

    // 3) SNI 托盘（Linux；自绘 dbusmenu，保 Deepin 23 兼容语义）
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
            let _ = tray
                .set_menu(vec![
                    MenuItem {
                        id: ACTION_STATUS_ROW,
                        label: format!(
                            "v{} · 启动中…",
                            env!("CARGO_PKG_VERSION")
                        ),
                        kind: MenuKind::Standard,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_OPEN_CONSOLE,
                        label: "打开控制台".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_REFRESH,
                        label: "立即刷新".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: None,
                    },
                    MenuItem {
                        id: 0,
                        label: String::new(),
                        kind: MenuKind::Separator,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_AUTOSTART,
                        label: "开机自启".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: Some(autostart_on),
                    },
                    MenuItem {
                        id: 0,
                        label: String::new(),
                        kind: MenuKind::Separator,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_ABOUT,
                        label: format!(
                            "关于 session-trail（v{}）",
                            env!("CARGO_PKG_VERSION")
                        ),
                        kind: MenuKind::Standard,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: 0,
                        label: String::new(),
                        kind: MenuKind::Separator,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_QUIT,
                        label: "退出".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: None,
                    },
                ])
                .await;
            // 服务已就绪：状态行换成运行中（触发面板 AboutToShow 重拉）
            let port = runtime_url_port(&localized);
            let _ = tray
                .set_menu(vec![
                    MenuItem {
                        id: ACTION_STATUS_ROW,
                        label: format!(
                            "v{} · 运行中 127.0.0.1:{}",
                            env!("CARGO_PKG_VERSION"),
                            port
                        ),
                        kind: MenuKind::Standard,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_OPEN_CONSOLE,
                        label: "打开控制台".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_REFRESH,
                        label: "立即刷新".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: None,
                    },
                    MenuItem {
                        id: 0,
                        label: String::new(),
                        kind: MenuKind::Separator,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_AUTOSTART,
                        label: "开机自启".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: Some(autostart_on),
                    },
                    MenuItem {
                        id: 0,
                        label: String::new(),
                        kind: MenuKind::Separator,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_ABOUT,
                        label: format!(
                            "关于 session-trail（v{}）",
                            env!("CARGO_PKG_VERSION")
                        ),
                        kind: MenuKind::Standard,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: 0,
                        label: String::new(),
                        kind: MenuKind::Separator,
                        enabled: false,
                        checked: None,
                    },
                    MenuItem {
                        id: ACTION_QUIT,
                        label: "退出".to_string(),
                        kind: MenuKind::Standard,
                        enabled: true,
                        checked: None,
                    },
                ])
                .await;
            // 托盘图标 Activate = 打开控制台（menu id 也走同通道）
            spawn_action_loop(handle.clone(), tray, action_rx);
        }
        Err(error) => eprintln!("[tray] {error}"),
    }
}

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
                    ACTION_QUIT => {
                        handle.exit(0);
                    }
                    _ => {}
                }
            }
        })
        .expect("spawn tray action loop");
}

fn autostart_enabled(handle: &AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    handle.autolaunch().is_enabled().unwrap_or(false)
}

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

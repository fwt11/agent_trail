//! 桌面通知（零新依赖）：Linux 走 freedesktop Notifications（zbus 已有依赖），
//! 其他平台暂不实现——Windows/macOS 待真机验证阶段接 tauri notification 插件。
//!
//! 动机（2026-12-08）：审批请求只有侧栏锈红小徽标 + 线程内轮询卡两个入口，
//! 用户盯着对话流只看到"停了"，5 分钟后回合被审批超时杀掉还以为 agent 自己停了。
//! 通知失败只记日志——审批仍有徽标与卡片兜底，绝不能因通知失败影响回合。

/// 发一条桌面通知；成功返回 true。app_name 固定 session-trail，title 为线程标题，
/// body 为审批标题。
pub async fn send_approval(title: &str, body: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        send_freedesktop("session-trail", title, body).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (title, body);
        crate::logging::info("notify: desktop notification not implemented on this platform yet");
        false
    }
}

#[cfg(target_os = "linux")]
async fn send_freedesktop(app_name: &str, title: &str, body: &str) -> bool {
    use zbus::zvariant::Value;
    let connection = match zbus::connection::Builder::session() {
        Ok(builder) => match builder.build().await {
            Ok(connection) => connection,
            Err(error) => {
                crate::logging::warn(&format!("notify: session bus unavailable: {error}"));
                return false;
            }
        },
        Err(error) => {
            crate::logging::warn(&format!("notify: session bus unavailable: {error}"));
            return false;
        }
    };
    let call = connection
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                app_name,
                0u32, // replaces_id
                "",   // app_icon
                title,
                body,
                Vec::<String>::new(),            // actions
                std::collections::HashMap::<String, Value>::new(), // hints
                10_000i32,                       // expire_timeout ms
            ),
        )
        .await;
    match call {
        Ok(_) => true,
        Err(error) => {
            crate::logging::warn(&format!("notify: {error}"));
            false
        }
    }
}

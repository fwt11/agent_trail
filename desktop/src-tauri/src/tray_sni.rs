//! tray/sni.py 的 Rust 对应物：手写 StatusNotifierItem + com.canonical.dbusmenu。
//!
//! 为什么不用 tauri 内置托盘：Linux 上 tauri 走 libappindicator(libayatana)，
//! 在 Deepin 23 的 dde-session-dae 上不渲染（这正是 Python 版手写 SNI 的
//! 起因）。必须保真的 dde 兼容语义（sni.py:212-382）：
//! - 持有总线名 `org.kde.StatusNotifierItem-<pid>-1`，注册时把**总线名**传给
//!   watcher（dde 按总线名/对象路径记录，传对象路径会被记成唯一名不渲染）
//! - AboutToShow 用 dirty-flag 答复（revision != 上次被 GetLayout 的 revision）
//! - set_menu 发 LayoutUpdated(revision, 0) + ItemsPropertiesUpdated(a(ia{sv})as，
//!   规范签名不带 revision、removedIds 空数组）

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Value};

/// 托盘菜单项（对齐 Python 菜单模型：整体重建 + revision 通知）
#[derive(Clone, Debug)]
pub struct MenuItem {
    pub id: i32,
    pub label: String,
    /// separator 只占位不可点
    pub kind: MenuKind,
    pub enabled: bool,
    /// checkmark 菜单（开机自启）当前状态；None 表示普通项
    pub checked: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Standard,
    Separator,
}

struct MenuState {
    items: Vec<MenuItem>,
    revision: u32,
    fetched_revision: u32,
}

#[derive(Clone)]
pub struct SniMenu {
    state: Arc<Mutex<MenuState>>,
    actions: std::sync::mpsc::Sender<i32>,
}

impl SniMenu {
    fn new(actions: std::sync::mpsc::Sender<i32>) -> Self {
        SniMenu {
            state: Arc::new(Mutex::new(MenuState {
                items: Vec::new(),
                revision: 1,
                fetched_revision: 0,
            })),
            actions,
        }
    }

    /// set_menu：整体替换 + revision+1 + 双通道通知
    async fn set_menu(&self, emitter: &SignalEmitter<'_>, items: Vec<MenuItem>) {
        // 作用域块内完成状态变更：MutexGuard 非 Send，不能跨 await 存活
        let revision = {
            let mut state = self.state.lock().unwrap();
            state.items = items;
            state.revision += 1;
            state.revision
        };
        use zbus::zvariant::OwnedValue;
        // LayoutUpdated(revision, root=0)：让面板重拉布局
        let _ = Self::layout_updated(emitter, revision, 0).await;
        // ItemsPropertiesUpdated(a(ia{sv})as)：规范签名，removedIds 空
        let _ = Self::items_properties_updated(
            emitter,
            vec![(
                0,
                HashMap::<String, OwnedValue>::from([(
                    "children-display".to_string(),
                    OwnedValue::try_from(Value::from("submenu".to_string())).expect("static value"),
                )]),
            )],
            Vec::<(i32, Vec<String>)>::new(),
        )
        .await;
    }

    #[allow(dead_code)] // 调试/后续菜单局部更新使用
    pub async fn items(&self) -> Vec<MenuItem> {
        self.state.lock().unwrap().items.clone()
    }

    fn node_properties(item: Option<&MenuItem>) -> HashMap<String, Value<'static>> {
        let mut properties: HashMap<String, Value<'static>> = HashMap::new();
        match item {
            None => {
                // 根节点
                properties.insert("children-display".to_string(), Value::from("submenu"));
            }
            Some(item) if item.kind == MenuKind::Separator => {
                properties.insert("type".to_string(), Value::from("separator"));
                properties.insert("visible".to_string(), Value::from(true));
            }
            Some(item) => {
                properties.insert("type".to_string(), Value::from("standard"));
                properties.insert("label".to_string(), Value::from(item.label.clone()));
                properties.insert("enabled".to_string(), Value::from(item.enabled));
                properties.insert("visible".to_string(), Value::from(true));
                if item.checked.is_some() {
                    properties.insert("toggle-type".to_string(), Value::from("checkmark"));
                    properties.insert(
                        "toggle-state".to_string(),
                        Value::from(i32::from(item.checked.unwrap_or(false))),
                    );
                }
            }
        }
        properties
    }

    fn layout_children(state: &MenuState) -> Vec<Value<'static>> {
        state
            .items
            .iter()
            .map(|item| {
                Value::from((
                    item.id,
                    Self::node_properties(Some(item)),
                    Vec::<Value<'static>>::new(),
                ))
            })
            .collect()
    }
}

/// com.canonical.dbusmenu 接口（Version=3；语义对齐 sni.py:279-382）
#[zbus::interface(name = "com.canonical.dbusmenu")]
impl SniMenu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".to_string()
    }

    // GetLayout 返回 (u revision, (ia{sv}av) 根节点)
    fn get_layout(
        &self,
        parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, (i32, HashMap<String, Value<'static>>, Vec<Value<'static>>))> {
        let mut state = self.state.lock().unwrap();
        state.fetched_revision = state.revision;
        let revision = state.revision;
        let children = Self::layout_children(&state);
        drop(state);
        if parent_id != 0 {
            return Err(zbus::fdo::Error::Failed("no such node".to_string()));
        }
        let root = (
            0_i32,
            Self::node_properties(None),
            children,
        );
        Ok((revision, root))
    }

    fn about_to_show(&self, _id: i32) -> zbus::fdo::Result<bool> {
        // dirty-flag：revision 与面板上次 GetLayout 的 revision 不同 → True，
        // 面板会重新 GetLayout（dde 只在注册时拉一次、此后全信本返回值）
        let state = self.state.lock().unwrap();
        Ok(state.revision != state.fetched_revision)
    }

    fn event(
        &self,
        _id: i32,
        event_id: String,
        _data: Value<'_>,
        _timestamp: u32,
    ) -> zbus::fdo::Result<()> {
        if event_id == "clicked" {
            // 点击回应用层（动作在 app 层执行：打开控制台/刷新/退出…）
            let _ = self.actions.send(_id);
        }
        Ok(())
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> zbus::fdo::Result<Vec<(i32, HashMap<String, Value<'static>>)>> {
        let state = self.state.lock().unwrap();
        Ok(ids
            .into_iter()
            .filter_map(|id| {
                if id == 0 {
                    return Some((0, Self::node_properties(None)));
                }
                state
                    .items
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| (id, Self::node_properties(Some(item))))
            })
            .collect())
    }

    fn get_property(
        &self,
        id: i32,
        name: String,
    ) -> zbus::fdo::Result<zbus::zvariant::OwnedValue> {
        let state = self.state.lock().unwrap();
        let item = if id == 0 {
            None
        } else {
            state.items.iter().find(|item| item.id == id)
        };
        let properties = item
            .map(|item| Self::node_properties(Some(item)))
            .unwrap_or_else(|| Self::node_properties(None));
        match properties.get(&name) {
            Some(value) => value
                .try_to_owned()
                .map_err(|error| zbus::fdo::Error::Failed(error.to_string())),
            None => Err(zbus::fdo::Error::Failed("no such property".to_string())),
        }
    }

    // 信号声明（zbus 自动导出）
    #[zbus(signal)]
    pub async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn items_properties_updated(
        emitter: &SignalEmitter<'_>,
        changed_props: Vec<(i32, HashMap<String, zbus::zvariant::OwnedValue>)>,
        removed_props: Vec<(i32, Vec<String>)>,
    ) -> zbus::Result<()>;
}

/// org.kde.StatusNotifierItem 属性接口（M1 只读属性 + Activate）
pub struct SniItem {
    title: String,
    tooltip_title: String,
    tooltip_body: String,
    icon_pixmap: Arc<Pixmap>,
    menu_path: ObjectPath<'static>,
}

pub struct Pixmap {
    pub width: i32,
    pub height: i32,
    /// ARGB 字节序（dbusmenu spec：a(u) 每像素主机字节序 ARGB）
    pub pixels: Vec<u8>,
}

fn decode_png_bytes(data: &[u8]) -> Result<Pixmap, String> {
    let decoded = image::load_from_memory(data).map_err(|error| format!("decode icon: {error}"))?;
    let rgba = decoded.to_rgba8();
    let (width, height) = (rgba.width() as i32, rgba.height() as i32);
    // RGBA → ARGB
    let mut pixels = Vec::with_capacity(rgba.len());
    for chunk in rgba.chunks_exact(4) {
        pixels.push(chunk[3]); // A
        pixels.push(chunk[0]); // R
        pixels.push(chunk[1]); // G
        pixels.push(chunk[2]); // B
    }
    Ok(Pixmap {
        width,
        height,
        pixels,
    })
}

/// IconPixmap 类型：(i width, i height, a(u) ARGB)——zvariant 序列化为
/// (i32, i32, Vec<u32>)
type IconPixmapTuple = (i32, i32, Vec<u32>);

fn pixmap_tuple(pixmap: &Pixmap) -> IconPixmapTuple {
    let words: Vec<u32> = pixmap
        .pixels
        .chunks_exact(4)
        .map(|chunk| {
            u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        })
        .collect();
    (pixmap.width, pixmap.height, words)
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl SniItem {
    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".to_string()
    }

    #[zbus(property)]
    fn id(&self) -> String {
        self.title.clone()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.title.clone()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".to_string()
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<IconPixmapTuple> {
        vec![pixmap_tuple(&self.icon_pixmap)]
    }

    #[zbus(property)]
    fn tool_tip(
        &self,
    ) -> (String, Vec<IconPixmapTuple>, String, String) {
        (
            String::new(),
            Vec::new(),
            self.tooltip_title.clone(),
            self.tooltip_body.clone(),
        )
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        self.menu_path.clone()
    }

    /// 托盘图标左键/Activate = 打开控制台（对齐 bind_activate）
    fn activate(&self, _x: i32, _y: i32) -> zbus::fdo::Result<()> {
        // 动作 id 0 约定为「打开控制台」（菜单模型里同样保留 id）
        Ok(())
    }

    fn secondary_activate(&self, _x: i32, _y: i32) -> zbus::fdo::Result<()> {
        Ok(())
    }

    #[zbus(signal)]
    pub async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// 托盘运行句柄：set_menu / 更新状态行
pub struct TrayHandle {
    #[allow(dead_code)] // 后续图标动态更新使用
    connection: zbus::Connection,
    menu: SniMenu,
    emitter: SignalEmitter<'static>,
    items: std::sync::Mutex<Vec<MenuItem>>,
}

impl TrayHandle {
    /// 整体重建菜单（M1 菜单项由 app 层组装）
    pub async fn set_menu(&self, items: Vec<MenuItem>) {
        *self.items.lock().unwrap() = items.clone();
        self.menu.set_menu(&self.emitter, items).await;
    }

    /// 开机自启勾选态变化后整体重发（dde 需要 revision+1 才会重拉）
    pub async fn refresh_autostart(&self, enabled: bool) {
        let mut items = self.items.lock().unwrap().clone();
        for item in &mut items {
            if item.checked.is_some() {
                item.checked = Some(enabled);
            }
        }
        self.menu.set_menu(&self.emitter, items).await;
    }

    #[allow(dead_code)] // 后续图标动态更新使用
    pub fn connection(&self) -> &zbus::Connection {
        &self.connection
    }
}

/// 启动 SNI 托盘：持总线名 → 导出两个对象 → 向 watcher 注册（总线名）。
/// 图标以 PNG 字节传入（编译期内嵌，免去运行时路径依赖）。
#[allow(clippy::too_many_arguments)]
pub async fn start(
    title: String,
    tooltip_title: String,
    tooltip_body: String,
    icon_png_bytes: &[u8],
    actions: std::sync::mpsc::Sender<i32>,
) -> Result<TrayHandle, String> {
    let pid = std::process::id();
    let bus_name = format!("org.kde.StatusNotifierItem-{pid}-1");
    let pixmap = decode_png_bytes(icon_png_bytes)?;
    let menu = SniMenu::new(actions);
    let item = SniItem {
        title,
        tooltip_title,
        tooltip_body,
        icon_pixmap: Arc::new(pixmap),
        menu_path: ObjectPath::try_from("/StatusNotifierMenu".to_string())
            .expect("static menu path"),
    };
    let connection = zbus::connection::Builder::session()
        .map_err(|error| format!("session bus: {error}"))?
        .name(bus_name.as_str())
        .map_err(|error| format!("claim bus name: {error}"))?
        .serve_at("/StatusNotifierItem", item)
        .map_err(|error| format!("serve item: {error}"))?
        .serve_at("/StatusNotifierMenu", menu.clone())
        .map_err(|error| format!("serve menu: {error}"))?
        .build()
        .await
        .map_err(|error| format!("dbus connect: {error}"))?;
    let emitter = SignalEmitter::new(&connection, "/StatusNotifierMenu")
        .map_err(|error| format!("emitter: {error}"))?;
    // 向 StatusNotifierWatcher 注册：先 org.kde，失败退 org.freedesktop
    // （传总线名，dde 按「总线名/对象路径」记录）
    let registered = register_with(&connection, "org.kde.StatusNotifierWatcher", &bus_name)
        .await
        || register_with(&connection, "org.freedesktop.StatusNotifierWatcher", &bus_name).await;
    if !registered {
        return Err("no StatusNotifierWatcher on session bus".to_string());
    }
    Ok(TrayHandle {
        connection,
        menu,
        emitter,
        items: std::sync::Mutex::new(Vec::new()),
    })
}

async fn register_with(connection: &zbus::Connection, watcher: &str, bus_name: &str) -> bool {
    use zbus::proxy;

    #[proxy(
        interface = "org.kde.StatusNotifierWatcher",
        default_path = "/StatusNotifierWatcher"
    )]
    trait Watcher {
        fn register_status_notifier_item(&self, service: &str) -> zbus::Result<()>;
    }

    // dde watcher 按「总线名/对象路径」记录，注册传总线名
    let Ok(builder) = WatcherProxy::builder(connection).destination(watcher.to_string())
    else {
        return false;
    };
    let Ok(proxy) = builder.build().await else {
        return false;
    };
    proxy
        .register_status_notifier_item(bus_name)
        .await
        .is_ok()
}

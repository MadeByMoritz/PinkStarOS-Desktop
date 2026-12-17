// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! System tray after the StatusNotifierItem specification: an optional
//! StatusNotifierWatcher and a host that mirrors all items with their
//! com.canonical.dbusmenu menus as plain data. Icons are passed through as
//! names and pixmaps; the shell draws them.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

use futures_util::StreamExt;
use zbus::{
    interface, message::Header, object_server::SignalEmitter, Connection, MatchRule, MessageStream,
    OwnedVariant, Variant,
};

use crate::{
    dbus::{self, Activation, Props},
    event::lock,
    runtime::{Ctx, StateCell},
    ActionId, Availability, Error, Event,
};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";

/// Which roles this process takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayMode {
    /// Provide the watcher if nobody else does, and show items.
    WatcherAndHost,
    /// Only show the items of an existing watcher.
    HostOnly,
}

/// An ARGB32 image as items send it (network byte order, not
/// premultiplied).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixmap {
    /// Width.
    pub width: i32,
    /// Height.
    pub height: i32,
    /// `width * height * 4` bytes, A R G B per pixel.
    pub argb: Arc<[u8]>,
}

impl Pixmap {
    /// Converts to straight RGBA bytes.
    pub fn to_rgba(&self) -> Vec<u8> {
        self.argb
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|[a, r, g, b]| [*r, *g, *b, *a])
            .collect()
    }
}

/// An icon by theme name and/or pixmaps of several sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Icon {
    /// Theme icon name.
    pub name: String,
    /// Pixmaps, any sizes.
    pub pixmaps: Vec<Pixmap>,
}

impl Icon {
    /// No name and no pixmap.
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.pixmaps.is_empty()
    }

    /// The pixmap closest to `size` that is not smaller, else the largest.
    pub fn best_pixmap(&self, size: i32) -> Option<&Pixmap> {
        self.pixmaps
            .iter()
            .filter(|p| p.width >= size)
            .min_by_key(|p| p.width)
            .or_else(|| self.pixmaps.iter().max_by_key(|p| p.width))
    }
}

/// Tooltip of an item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolTip {
    /// Icon.
    pub icon: Icon,
    /// Title.
    pub title: String,
    /// Text, may contain simple markup.
    pub text: String,
}

/// Status of an item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemStatus {
    /// Not important; the shell may hide it.
    Passive,
    /// Normal.
    #[default]
    Active,
    /// Wants attention: show the attention icon.
    NeedsAttention,
}

/// Toggle state of a menu entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Toggle {
    /// Plain entry.
    #[default]
    None,
    /// Check box.
    Check(Option<bool>),
    /// Radio button.
    Radio(Option<bool>),
}

/// One entry of an item's menu, with its sub-entries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuItem {
    /// Id for [`Tray::menu_clicked`].
    pub id: i32,
    /// Label without mnemonic underscores.
    pub label: String,
    /// The mnemonic character, if any.
    pub mnemonic: Option<char>,
    /// It is a separator.
    pub separator: bool,
    /// Can be clicked.
    pub enabled: bool,
    /// Shown at all.
    pub visible: bool,
    /// Check box or radio state.
    pub toggle: Toggle,
    /// Theme icon name.
    pub icon_name: String,
    /// PNG data of the icon.
    pub icon_png: Option<Arc<[u8]>>,
    /// Key combinations, e.g. `[["Control", "q"]]`.
    pub shortcut: Vec<Vec<String>>,
    /// Opens a submenu.
    pub submenu: bool,
    /// Sub-entries.
    pub children: Vec<MenuItem>,
}

/// One tray item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayItem {
    /// Key for actions: bus name and object path.
    pub key: String,
    /// The item's own id (application name).
    pub id: String,
    /// Title.
    pub title: String,
    /// Category such as `ApplicationStatus` or `Hardware`.
    pub category: String,
    /// Status.
    pub status: ItemStatus,
    /// Normal icon.
    pub icon: Icon,
    /// Icon while it needs attention.
    pub attention_icon: Icon,
    /// Small overlay for the icon.
    pub overlay_icon: Icon,
    /// Extra directory to look up its icon names in.
    pub icon_theme_path: String,
    /// Tooltip.
    pub tooltip: Option<ToolTip>,
    /// A click should open the menu instead of activating.
    pub item_is_menu: bool,
    /// Root of the menu; its children are the top level entries.
    pub menu: Option<MenuItem>,
}

/// Snapshot of the tray.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayState {
    /// A watcher runs (ours or another one).
    pub watcher: Availability,
    /// This process is the watcher.
    pub own_watcher: bool,
    /// Items in registration order.
    pub items: Vec<TrayItem>,
}

/// Item key -> (bus name, object path, menu path), for actions.
type Targets = Arc<Mutex<HashMap<String, (String, String, Option<String>)>>>;

/// Handle of the tray module.
#[derive(Clone)]
pub struct Tray {
    ctx: Ctx,
    state: Arc<StateCell<TrayState>>,
    /// Where actions on an item go.
    targets: Targets,
}

impl Tray {
    pub(crate) fn start(ctx: &Ctx, mode: Option<TrayMode>) -> Self {
        let state = StateCell::new(TrayState::default(), ctx.events().clone(), Event::Tray);
        let targets: Targets = Arc::default();
        if let (Some(mode), Some(conn)) = (mode, ctx.session()) {
            let s = state.clone();
            let t = targets.clone();
            ctx.spawn("tray", async move {
                if mode == TrayMode::WatcherAndHost {
                    match start_watcher(&conn).await {
                        Ok(own) => s.update(|st| st.own_watcher = own),
                        Err(e) => tracing::info!(error = %e, "tray watcher not started"),
                    }
                }
                host(conn, s, t).await;
            });
        }
        Self {
            ctx: ctx.clone(),
            state,
            targets,
        }
    }

    /// Current snapshot.
    pub fn state(&self) -> TrayState {
        self.state.get()
    }

    fn item_call<B>(&self, name: &'static str, key: &str, method: &'static str, body: B) -> ActionId
    where
        B: serde::Serialize + zbus::DynamicType + Send + Sync + 'static,
    {
        let conn = self.ctx.session();
        let target = lock(&self.targets).get(key).cloned();
        self.ctx.action(name, async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            let (bus, path, _) =
                target.ok_or(Error::InvalidArgument("unknown tray item".into()))?;
            dbus::call_quick::<_, ()>(&conn, &bus, &path, ITEM, method, &body).await?;
            Ok(())
        })
    }

    /// Primary click at screen position `x`, `y`.
    pub fn activate(&self, key: &str, x: i32, y: i32) -> ActionId {
        self.item_call("tray-activate", key, "Activate", (x, y))
    }

    /// Middle click.
    pub fn secondary_activate(&self, key: &str, x: i32, y: i32) -> ActionId {
        self.item_call("tray-secondary", key, "SecondaryActivate", (x, y))
    }

    /// Asks the item to show its own context menu (items without dbusmenu).
    pub fn context_menu(&self, key: &str, x: i32, y: i32) -> ActionId {
        self.item_call("tray-context-menu", key, "ContextMenu", (x, y))
    }

    /// Scroll on the item; `vertical` false means horizontal.
    pub fn scroll(&self, key: &str, delta: i32, vertical: bool) -> ActionId {
        let orientation = if vertical { "vertical" } else { "horizontal" };
        self.item_call("tray-scroll", key, "Scroll", (delta, orientation))
    }

    fn menu_call(
        &self,
        name: &'static str,
        key: &str,
        id: i32,
        event: Option<&'static str>,
    ) -> ActionId {
        let conn = self.ctx.session();
        let target = lock(&self.targets).get(key).cloned();
        self.ctx.action(name, async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            let (bus, _, menu) =
                target.ok_or(Error::InvalidArgument("unknown tray item".into()))?;
            let menu = menu.ok_or(Error::InvalidArgument("item has no menu".into()))?;
            match event {
                Some(ev) => {
                    // The timestamp is unknown here; 0 lets the application
                    // use the current time.
                    dbus::call_quick::<_, ()>(
                        &conn,
                        &bus,
                        &menu,
                        MENU,
                        "Event",
                        &(id, ev, Variant::from(0i32), 0u32),
                    )
                    .await?
                }
                None => {
                    let _: bool =
                        dbus::call_quick(&conn, &bus, &menu, MENU, "AboutToShow", &id).await?;
                }
            }
            Ok(())
        })
    }

    /// A menu entry was clicked.
    pub fn menu_clicked(&self, key: &str, id: i32) -> ActionId {
        self.menu_call("tray-menu-clicked", key, id, Some("clicked"))
    }

    /// A (sub)menu is about to open; lets the application update it.
    pub fn menu_about_to_show(&self, key: &str, id: i32) -> ActionId {
        self.menu_call("tray-menu-about-to-show", key, id, None)
    }

    /// A (sub)menu was opened.
    pub fn menu_opened(&self, key: &str, id: i32) -> ActionId {
        self.menu_call("tray-menu-opened", key, id, Some("opened"))
    }

    /// A (sub)menu was closed.
    pub fn menu_closed(&self, key: &str, id: i32) -> ActionId {
        self.menu_call("tray-menu-closed", key, id, Some("closed"))
    }
}

/// Splits a watcher entry into bus name and object path. Entries are
/// `bus/path`; a bare bus name means the default path.
pub(crate) fn split_key(key: &str) -> (String, String) {
    match key.find('/') {
        Some(i) => (key[..i].to_owned(), key[i..].to_owned()),
        None => (key.to_owned(), "/StatusNotifierItem".to_owned()),
    }
}

fn label_and_mnemonic(raw: &str) -> (String, Option<char>) {
    let mut out = String::with_capacity(raw.len());
    let mut mnemonic = None;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '_' {
            match chars.next() {
                Some('_') => out.push('_'),
                Some(next) => {
                    if mnemonic.is_none() {
                        mnemonic = Some(next.to_ascii_lowercase());
                    }
                    out.push(next);
                }
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    (out, mnemonic)
}

/// Parses one `(ia{sv}av)` node of a dbusmenu layout.
pub(crate) fn parse_menu(v: &Variant<'_>) -> Option<MenuItem> {
    let f = dbus::v_fields(v);
    let id = f
        .first()
        .and_then(dbus::v_i64)
        .and_then(|n| i32::try_from(n).ok())?;
    let props: HashMap<String, &Variant<'_>> = f
        .get(1)
        .map(dbus::v_dict)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let children: Vec<MenuItem> = f
        .get(2)
        .map(dbus::v_array)
        .unwrap_or_default()
        .iter()
        .filter_map(parse_menu)
        .collect();
    Some(menu_item(id, &props, children))
}

fn menu_item(id: i32, props: &HashMap<String, &Variant<'_>>, children: Vec<MenuItem>) -> MenuItem {
    let s = |k: &str| props.get(k).and_then(|v| dbus::v_str(v));
    let b = |k: &str, d: bool| props.get(k).and_then(|v| dbus::v_bool(v)).unwrap_or(d);
    let (label, mnemonic) = label_and_mnemonic(&s("label").unwrap_or_default());
    let state = props
        .get("toggle-state")
        .and_then(|v| dbus::v_i64(v))
        .and_then(|n| match n {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        });
    let toggle = match s("toggle-type").as_deref() {
        Some("checkmark") => Toggle::Check(state),
        Some("radio") => Toggle::Radio(state),
        _ => Toggle::None,
    };
    let shortcut = props
        .get("shortcut")
        .map(|v| dbus::v_array(v).iter().map(dbus::v_strs).collect())
        .unwrap_or_default();
    MenuItem {
        id,
        label,
        mnemonic,
        separator: s("type").as_deref() == Some("separator"),
        enabled: b("enabled", true),
        visible: b("visible", true),
        toggle,
        icon_name: s("icon-name").unwrap_or_default(),
        icon_png: props
            .get("icon-data")
            .map(|v| dbus::v_bytes(v))
            .filter(|d| !d.is_empty())
            .map(Into::into),
        shortcut,
        submenu: s("children-display").as_deref() == Some("submenu") || !children.is_empty(),
        children,
    }
}

fn pixmaps(v: Option<&Variant<'_>>) -> Vec<Pixmap> {
    v.map(dbus::v_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| {
            let f = dbus::v_fields(p);
            let width = f
                .first()
                .and_then(dbus::v_i64)
                .and_then(|n| i32::try_from(n).ok())?;
            let height = f
                .get(1)
                .and_then(dbus::v_i64)
                .and_then(|n| i32::try_from(n).ok())?;
            let data = f.get(2).map(dbus::v_bytes)?;
            let expected = usize::try_from(width).ok()? * usize::try_from(height).ok()? * 4;
            (data.len() == expected && expected > 0).then(|| Pixmap {
                width,
                height,
                argb: data.into(),
            })
        })
        .collect()
}

/// Builds an item from its properties (menu is filled in separately).
pub(crate) fn item_from(key: &str, p: &Props) -> TrayItem {
    let tooltip = p.get("ToolTip").and_then(|v| {
        let f = dbus::v_fields(v);
        if f.len() < 4 {
            return None;
        }
        Some(ToolTip {
            icon: Icon {
                name: dbus::v_str(&f[0]).unwrap_or_default(),
                pixmaps: pixmaps(Some(&f[1])),
            },
            title: dbus::v_str(&f[2]).unwrap_or_default(),
            text: dbus::v_str(&f[3]).unwrap_or_default(),
        })
    });
    TrayItem {
        key: key.to_owned(),
        id: p.string("Id"),
        title: p.string("Title"),
        category: p.string("Category"),
        status: match p.str("Status").as_deref() {
            Some("Passive") => ItemStatus::Passive,
            Some("NeedsAttention") => ItemStatus::NeedsAttention,
            _ => ItemStatus::Active,
        },
        icon: Icon {
            name: p.string("IconName"),
            pixmaps: pixmaps(p.get("IconPixmap")),
        },
        attention_icon: Icon {
            name: p.string("AttentionIconName"),
            pixmaps: pixmaps(p.get("AttentionIconPixmap")),
        },
        overlay_icon: Icon {
            name: p.string("OverlayIconName"),
            pixmaps: pixmaps(p.get("OverlayIconPixmap")),
        },
        icon_theme_path: p.string("IconThemePath"),
        tooltip: tooltip
            .filter(|t| !(t.title.is_empty() && t.text.is_empty() && t.icon.is_empty())),
        item_is_menu: p.bool("ItemIsMenu"),
        menu: None,
    }
}

/// The watcher: a registry of items and hosts.
struct Watcher {
    items: Mutex<Vec<String>>,
    hosts: Mutex<Vec<String>>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        service: String,
    ) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        // Ayatana style items pass their object path instead of a name.
        let key = if service.starts_with('/') {
            format!("{sender}{service}")
        } else if service.contains('/') {
            service
        } else {
            format!("{service}/StatusNotifierItem")
        };
        let added = {
            let mut items = lock(&self.items);
            if items.contains(&key) {
                false
            } else {
                items.push(key.clone());
                true
            }
        };
        if added {
            let _ = Self::status_notifier_item_registered(&emitter, &key).await;
            let _ = self
                .registered_status_notifier_items_changed(&emitter)
                .await;
        }
    }

    async fn register_status_notifier_host(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        service: String,
    ) {
        let first = {
            let mut hosts = lock(&self.hosts);
            let first = hosts.is_empty();
            if !hosts.contains(&service) {
                hosts.push(service);
            }
            first
        };
        let _ = Self::status_notifier_host_registered(&emitter).await;
        if first {
            let _ = self
                .is_status_notifier_host_registered_changed(&emitter)
                .await;
        }
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        lock(&self.items).clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        !lock(&self.hosts).is_empty()
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_unregistered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Exports the watcher and tries to own its name without taking it from
/// another desktop component. Returns whether we own it.
async fn start_watcher(conn: &Connection) -> zbus::Result<bool> {
    let watcher = Watcher {
        items: Mutex::new(Vec::new()),
        hosts: Mutex::new(Vec::new()),
    };
    conn.object_server().at(WATCHER_PATH, watcher).await?;
    let reply = conn
        .request_name_with_flags(WATCHER, zbus::fdo::RequestNameFlags::DO_NOT_QUEUE)
        .await?;
    let own = matches!(
        reply,
        zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner
    );
    if own {
        let c = conn.clone();
        if let Ok(rt) = zruntime::SharedRuntime::current() {
            rt.spawn("tray-watcher-gc", async move {
                if let Err(e) = collect_vanished(c).await {
                    tracing::info!(error = %e, "tray watcher cleanup stopped");
                }
            })
            .detach();
        }
    }
    Ok(own)
}

/// Removes items and hosts whose bus connection went away.
async fn collect_vanished(conn: Connection) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(dbus::DBUS_NAME)
        .interface(dbus::DBUS_NAME)
        .member("NameOwnerChanged")
        .build()?;
    let mut stream = MessageStream::for_match_rule(rule, &conn, None).await?;
    let iface = conn
        .object_server()
        .interface::<_, Watcher>(WATCHER_PATH)
        .await?;
    while let Some(msg) = stream.next().await {
        let Ok((name, old, new)) = msg?.body().deserialize::<(String, String, String)>() else {
            continue;
        };
        if !new.is_empty() || old.is_empty() {
            continue;
        }
        let watcher = iface.get().await;
        let gone: Vec<String> = {
            let mut items = lock(&watcher.items);
            let gone = items
                .iter()
                .filter(|k| {
                    let (bus, _) = split_key(k);
                    bus == name || bus == old
                })
                .cloned()
                .collect::<Vec<_>>();
            items.retain(|k| !gone.contains(k));
            gone
        };
        let host_gone = {
            let mut hosts = lock(&watcher.hosts);
            let before = hosts.len();
            hosts.retain(|h| *h != name && *h != old);
            before != hosts.len()
        };
        let emitter = iface.signal_emitter();
        for key in &gone {
            let _ = Watcher::status_notifier_item_unregistered(emitter, key).await;
        }
        if !gone.is_empty() {
            let _ = watcher
                .registered_status_notifier_items_changed(emitter)
                .await;
        }
        if host_gone {
            let _ = Watcher::status_notifier_host_unregistered(emitter).await;
        }
    }
    Ok(())
}

async fn host(conn: Connection, state: Arc<StateCell<TrayState>>, targets: Targets) {
    let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    if let Err(e) = conn
        .request_name_with_flags(
            host_name.as_str(),
            zbus::fdo::RequestNameFlags::DO_NOT_QUEUE,
        )
        .await
    {
        tracing::debug!(error = %e, "tray host name not taken");
    }
    let down = state.clone();
    let down_targets = targets.clone();
    dbus::supervise(
        conn,
        &[WATCHER],
        Activation::Never,
        move || {
            lock(&down_targets).clear();
            down.update(|s| {
                s.watcher = Availability::Unavailable;
                s.items.clear();
            })
        },
        move |conn, _, owner| {
            let state = state.clone();
            let targets = targets.clone();
            let host_name = host_name.clone();
            async move { run_host(conn, owner, host_name, state, targets).await }
        },
    )
    .await;
}

/// Per item: its bus owner (to match signals), path and menu path.
struct Tracked {
    owner: String,
    bus: String,
    path: String,
    menu: Option<String>,
}

async fn fetch_item(conn: &Connection, key: &str) -> Option<(Tracked, TrayItem)> {
    let (bus, path) = split_key(key);
    let owner = dbus::name_owner(conn, &bus).await?;
    let props: HashMap<String, OwnedVariant> =
        dbus::call_quick(conn, &bus, &path, dbus::PROPS_IFACE, "GetAll", &ITEM)
            .await
            .ok()?;
    let props = Props(props);
    let mut item = item_from(key, &props);
    let menu = props.path("Menu");
    if let Some(m) = &menu {
        item.menu = fetch_menu(conn, &bus, m).await;
    }
    Some((
        Tracked {
            owner,
            bus,
            path,
            menu,
        },
        item,
    ))
}

/// Top level node of `GetLayout`; deeper nodes arrive as variants.
#[derive(serde::Deserialize, zbus::Type)]
struct Layout(i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

async fn fetch_menu(conn: &Connection, bus: &str, path: &str) -> Option<MenuItem> {
    let empty: Vec<String> = Vec::new();
    match dbus::call_quick::<_, (u32, Layout)>(
        conn,
        bus,
        path,
        MENU,
        "GetLayout",
        &(0i32, -1i32, empty),
    )
    .await
    {
        Ok((_, Layout(id, props, children))) => {
            let props: HashMap<String, &Variant<'_>> =
                props.iter().map(|(k, v)| (k.clone(), &**v)).collect();
            let children = children.iter().filter_map(|c| parse_menu(c)).collect();
            Some(menu_item(id, &props, children))
        }
        Err(e) => {
            tracing::debug!(bus, path, error = %e, "GetLayout failed");
            None
        }
    }
}

async fn run_host(
    conn: Connection,
    owner: String,
    host_name: String,
    state: Arc<StateCell<TrayState>>,
    targets: Targets,
) -> zbus::Result<()> {
    let mut watcher_signals = dbus::signals_from(&conn, &owner).await?;
    // Item and menu signals come from many senders; two rules cover them.
    let item_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(ITEM)
        .build()?;
    let menu_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(MENU)
        .build()?;
    let item_signals = MessageStream::for_match_rule(item_rule, &conn, None).await?;
    let menu_signals = MessageStream::for_match_rule(menu_rule, &conn, None).await?;
    let mut app_signals = futures_util::stream::select(item_signals, menu_signals);

    if let Err(e) = dbus::call::<_, ()>(
        &conn,
        WATCHER,
        WATCHER_PATH,
        WATCHER,
        "RegisterStatusNotifierHost",
        &host_name,
    )
    .await
    {
        tracing::debug!(error = %e, "RegisterStatusNotifierHost failed");
    }
    let keys: Vec<String> = dbus::get_all(&conn, WATCHER, WATCHER_PATH, WATCHER)
        .await
        .map(|p| p.strs("RegisteredStatusNotifierItems"))
        .unwrap_or_default();
    let mut tracked: BTreeMap<String, Tracked> = BTreeMap::new();
    let mut items: Vec<TrayItem> = Vec::new();
    for key in keys {
        if let Some((t, item)) = fetch_item(&conn, &key).await {
            tracked.insert(key, t);
            items.push(item);
        }
    }
    let publish = |items: &[TrayItem], tracked: &BTreeMap<String, Tracked>| {
        *lock(&targets) = tracked
            .iter()
            .map(|(k, t)| (k.clone(), (t.bus.clone(), t.path.clone(), t.menu.clone())))
            .collect();
        state.update(|s| {
            s.watcher = Availability::Available;
            s.items = items.to_vec();
        });
    };
    publish(&items, &tracked);

    loop {
        let next = futures_util::future::select(watcher_signals.next(), app_signals.next()).await;
        let msg = match next {
            futures_util::future::Either::Left((Some(m), _)) => m?,
            futures_util::future::Either::Right((Some(m), _)) => m?,
            _ => return Ok(()),
        };
        let Some((iface, member, path)) = dbus::signal_parts(&msg) else {
            continue;
        };
        let sender = msg
            .header()
            .sender()
            .map(|s| s.to_string())
            .unwrap_or_default();
        match (iface.as_str(), member.as_str()) {
            (WATCHER, "StatusNotifierItemRegistered") => {
                let Ok(key) = msg.body().deserialize::<String>() else {
                    continue;
                };
                if tracked.contains_key(&key) {
                    continue;
                }
                if let Some((t, item)) = fetch_item(&conn, &key).await {
                    tracked.insert(key, t);
                    items.push(item);
                }
            }
            (WATCHER, "StatusNotifierItemUnregistered") => {
                let Ok(key) = msg.body().deserialize::<String>() else {
                    continue;
                };
                tracked.remove(&key);
                items.retain(|i| i.key != key);
            }
            (ITEM, _) => {
                let Some(key) = tracked
                    .iter()
                    .find(|(_, t)| t.owner == sender && t.path == path)
                    .map(|(k, _)| k.clone())
                else {
                    continue;
                };
                match fetch_item(&conn, &key).await {
                    Some((t, item)) => {
                        tracked.insert(key.clone(), t);
                        if let Some(slot) = items.iter_mut().find(|i| i.key == key) {
                            *slot = item;
                        }
                    }
                    None => {
                        tracked.remove(&key);
                        items.retain(|i| i.key != key);
                    }
                }
            }
            (MENU, "LayoutUpdated" | "ItemsPropertiesUpdated") => {
                let Some((key, bus)) = tracked
                    .iter()
                    .find(|(_, t)| t.owner == sender && t.menu.as_deref() == Some(path.as_str()))
                    .map(|(k, t)| (k.clone(), t.bus.clone()))
                else {
                    continue;
                };
                let menu = fetch_menu(&conn, &bus, &path).await;
                if let Some(slot) = items.iter_mut().find(|i| i.key == key) {
                    slot.menu = menu;
                }
            }
            _ => continue,
        }
        publish(&items, &tracked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_split() {
        assert_eq!(split_key(":1.4/org/x"), (":1.4".into(), "/org/x".into()));
        assert_eq!(
            split_key("org.app"),
            ("org.app".into(), "/StatusNotifierItem".into())
        );
    }

    #[test]
    fn mnemonics() {
        assert_eq!(label_and_mnemonic("_Quit"), ("Quit".into(), Some('q')));
        assert_eq!(label_and_mnemonic("Save__As"), ("Save_As".into(), None));
    }

    #[test]
    fn pixmap_conversion_and_choice() {
        let p = Pixmap {
            width: 1,
            height: 1,
            argb: vec![255, 1, 2, 3].into(),
        };
        assert_eq!(p.to_rgba(), vec![1, 2, 3, 255]);
        let icon = Icon {
            name: String::new(),
            pixmaps: vec![
                Pixmap {
                    width: 16,
                    height: 16,
                    argb: vec![0; 1024].into(),
                },
                Pixmap {
                    width: 32,
                    height: 32,
                    argb: vec![0; 4096].into(),
                },
            ],
        };
        assert_eq!(icon.best_pixmap(20).map(|p| p.width), Some(32));
        assert_eq!(icon.best_pixmap(64).map(|p| p.width), Some(32));
    }

    #[test]
    fn menu_layout_parses() {
        let child = zbus::Structure::builder()
            .add_field(5i32)
            .add_field(HashMap::from([
                ("label".to_owned(), Variant::from("_Open")),
                ("toggle-type".to_owned(), Variant::from("checkmark")),
                ("toggle-state".to_owned(), Variant::from(1i32)),
            ]))
            .add_field(Vec::<Variant<'_>>::new())
            .build();
        let child = match child {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let root = zbus::Structure::builder()
            .add_field(0i32)
            .add_field(HashMap::from([(
                "children-display".to_owned(),
                Variant::from("submenu"),
            )]))
            .add_field(vec![Variant::new(Variant::Structure(child))])
            .build();
        let root = match root {
            Ok(r) => Variant::Structure(r),
            Err(e) => panic!("{e}"),
        };
        let menu = parse_menu(&root);
        let Some(menu) = menu else {
            panic!("menu did not parse")
        };
        assert!(menu.submenu);
        assert_eq!(menu.children.len(), 1);
        let c = &menu.children[0];
        assert_eq!(c.id, 5);
        assert_eq!(c.label, "Open");
        assert_eq!(c.toggle, Toggle::Check(Some(true)));
        assert!(c.enabled && c.visible);
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Tray watcher and host with a mock StatusNotifierItem and dbusmenu.

mod common;

use std::collections::HashMap;

use common::*;
use pinkstar_system::{
    tray::{ItemStatus, Toggle, TrayMode},
    Availability, System,
};
use zbus::{
    interface, object_server::SignalEmitter, OwnedObjectPath, OwnedVariant, Structure, Variant,
};

/// Pixmaps as sent on the bus: width, height, ARGB bytes.
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;
/// One dbusmenu node: id, properties, children.
type Node = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

struct Item {
    title: String,
    calls: Calls,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn id(&self) -> String {
        "mock-app".into()
    }
    #[zbus(property)]
    fn title(&self) -> String {
        self.title.clone()
    }
    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".into()
    }
    #[zbus(property)]
    fn status(&self) -> String {
        "NeedsAttention".into()
    }
    #[zbus(property)]
    fn icon_name(&self) -> String {
        "mail-unread".into()
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmaps {
        vec![(2, 1, vec![255, 10, 20, 30, 128, 1, 2, 3])]
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixmaps, String, String) {
        (String::new(), Vec::new(), "Mock".into(), "3 unread".into())
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/MenuBar").unwrap_or_else(|e| panic!("{e}"))
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    fn activate(&self, x: i32, y: i32) {
        record(&self.calls, format!("Activate {x} {y}"));
    }
    async fn test_rename(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>, title: String) {
        self.title = title;
        let _ = Self::new_title(&e).await;
    }
    #[zbus(signal)]
    async fn new_title(e: &SignalEmitter<'_>) -> zbus::Result<()>;
}

struct Menu {
    calls: Calls,
}

fn node(
    id: i32,
    props: HashMap<String, Variant<'static>>,
    children: Vec<Variant<'static>>,
) -> Structure<'static> {
    Structure::builder()
        .add_field(id)
        .add_field(props)
        .add_field(children)
        .build()
        .unwrap_or_else(|e| panic!("{e}"))
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(&self, _parent: i32, _depth: i32, _props: Vec<String>) -> (u32, Node) {
        let open = node(
            5,
            HashMap::from([
                ("label".to_owned(), Variant::from("_Open")),
                ("toggle-type".to_owned(), Variant::from("checkmark")),
                ("toggle-state".to_owned(), Variant::from(1i32)),
            ]),
            Vec::new(),
        );
        let sep = node(
            6,
            HashMap::from([("type".to_owned(), Variant::from("separator"))]),
            Vec::new(),
        );
        let children = [open, sep]
            .into_iter()
            .map(|s| {
                OwnedVariant::try_from(Variant::Structure(s)).unwrap_or_else(|e| panic!("{e}"))
            })
            .collect();
        let props = HashMap::from([(
            "children-display".to_owned(),
            OwnedVariant::try_from(Variant::from("submenu")).unwrap_or_else(|e| panic!("{e}")),
        )]);
        (1, (0, props, children))
    }
    fn event(&self, id: i32, event_id: String, _data: OwnedVariant, _timestamp: u32) {
        record(&self.calls, format!("Event {id} {event_id}"));
    }
    fn about_to_show(&self, id: i32) -> bool {
        record(&self.calls, format!("AboutToShow {id}"));
        false
    }
}

#[test]
fn tray_watcher_host_and_menu() {
    let Some(bus) = TestBus::start() else { return };
    let calls = calls();
    let (sys, rx) = System::start(pinkstar_system::Config {
        tray: Some(TrayMode::WatcherAndHost),
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let tray = sys.tray();
    wait_until(&rx, "own watcher", || {
        let s = tray.state();
        s.own_watcher && s.watcher == Availability::Available
    });

    let address = bus.address.clone();
    let c = calls.clone();
    let mock = Mock::start(move || async move {
        let conn = connect(&address).await;
        conn.object_server()
            .at(
                "/StatusNotifierItem",
                Item {
                    title: "Mock".into(),
                    calls: c.clone(),
                },
            )
            .await
            .ok();
        conn.object_server()
            .at("/MenuBar", Menu { calls: c })
            .await
            .ok();
        conn.call_method(
            Some("org.kde.StatusNotifierWatcher"),
            "/StatusNotifierWatcher",
            Some("org.kde.StatusNotifierWatcher"),
            "RegisterStatusNotifierItem",
            &"/StatusNotifierItem",
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
        conn
    });
    wait_until(&rx, "item", || {
        tray.state().items.first().is_some_and(|i| i.menu.is_some())
    });
    let item = tray.state().items[0].clone();
    assert_eq!(item.id, "mock-app");
    assert_eq!(item.title, "Mock");
    assert_eq!(item.status, ItemStatus::NeedsAttention);
    assert_eq!(item.icon.name, "mail-unread");
    assert_eq!(item.icon.pixmaps.len(), 1);
    assert_eq!(
        item.icon.pixmaps[0].to_rgba(),
        vec![10, 20, 30, 255, 1, 2, 3, 128]
    );
    assert_eq!(
        item.tooltip.as_ref().map(|t| t.text.as_str()),
        Some("3 unread")
    );
    let menu = item.menu.clone().unwrap_or_default();
    assert_eq!(menu.children.len(), 2);
    assert_eq!(menu.children[0].label, "Open");
    assert_eq!(menu.children[0].toggle, Toggle::Check(Some(true)));
    assert!(menu.children[1].separator);

    let (bus_name, path) = item.key.split_at(item.key.find('/').unwrap_or(0));
    drive(
        &bus.address,
        bus_name,
        path,
        "org.kde.StatusNotifierItem",
        "TestRename",
        &"Renamed",
    );
    wait_until(&rx, "rename", || {
        tray.state()
            .items
            .first()
            .is_some_and(|i| i.title == "Renamed")
    });

    assert_eq!(action_result(&rx, tray.activate(&item.key, 10, 20)), Ok(()));
    wait_call(&calls, "Activate 10 20");
    assert_eq!(
        action_result(&rx, tray.menu_about_to_show(&item.key, 0)),
        Ok(())
    );
    wait_call(&calls, "AboutToShow 0");
    assert_eq!(action_result(&rx, tray.menu_clicked(&item.key, 5)), Ok(()));
    wait_call(&calls, "Event 5 clicked");

    drop(mock);
    wait_until(&rx, "item gone", || tray.state().items.is_empty());
}

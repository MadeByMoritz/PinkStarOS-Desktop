// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Dialogs stay above the window they belong to, also when another process
//! opens them and names the window through xdg-foreign (the file chooser of
//! the desktop portal does).

mod common;

use common::*;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2, zxdg_exporter_v2, zxdg_imported_v2, zxdg_importer_v2,
};

impl Dispatch<zxdg_exported_v2::ZxdgExportedV2, ()> for App {
    fn event(
        app: &mut Self,
        _: &zxdg_exported_v2::ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            app.globals.push((u32::MAX, format!("handle:{handle}")));
        }
    }
}

wayland_client::delegate_noop!(App: ignore zxdg_exporter_v2::ZxdgExporterV2);
wayland_client::delegate_noop!(App: ignore zxdg_importer_v2::ZxdgImporterV2);
wayland_client::delegate_noop!(App: ignore zxdg_imported_v2::ZxdgImportedV2);

fn bind<I>(w: &Window) -> I
where
    I: Proxy + 'static,
    App: Dispatch<I, ()>,
{
    let name = w
        .app
        .globals
        .iter()
        .find(|(_, i)| i == I::interface().name)
        .map(|(n, _)| *n)
        .unwrap_or_else(|| panic!("no {}", I::interface().name));
    w.registry.bind(name, 1, &w.queue.handle(), ())
}

fn info(comp: &Compositor, app_id: &str) -> pinkstar_ipc::WindowInfo {
    state(comp)
        .windows
        .into_iter()
        .find(|w| w.app_id == app_id)
        .unwrap_or_else(|| panic!("no window {app_id}"))
}

/// Focuses a window by a press on its left edge, which the dialog leaves
/// free.
fn click(comp: &Compositor, app_id: &str) {
    let w = info(comp, app_id);
    let r = ipc(
        comp,
        &pinkstar_ipc::Request::InjectPointer {
            x: f64::from(w.x + 12),
            y: f64::from(w.y + w.height / 2),
            button: Some("left".into()),
            scroll: 0,
        },
    );
    assert!(r.ok, "{:?}", r.error);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(focused(comp).app_id, app_id);
}

/// Whether the dialog covers its window where both are.
fn dialog_on_top(comp: &Compositor) {
    let w = info(comp, "dialog");
    let (x, y) = (w.x + w.width / 2, w.y + w.height / 2);
    wait_pixel(comp, x as u32, y as u32, [0, 0, 255], "dialog on top");
}

#[test]
fn a_dialog_of_another_process_stays_above_its_window() {
    let comp = start("dialogs");
    let mut main = open_window(&comp, "main");
    main.draw([0, 255, 0, 255]);
    let mut dialog = open_window(&comp, "dialog");
    dialog.draw([255, 0, 0, 255]);

    // The window goes in front before anyone said that they belong together.
    click(&comp, "main");

    let exporter: zxdg_exporter_v2::ZxdgExporterV2 = bind(&main);
    let _exported = exporter.export_toplevel(&main.surface, &main.queue.handle(), ());
    main.wait_for("handle", |a| {
        a.globals.iter().any(|(_, i)| i.starts_with("handle:"))
    });
    let handle = main
        .app
        .globals
        .iter()
        .find_map(|(_, i)| i.strip_prefix("handle:"))
        .unwrap_or_default()
        .to_owned();
    let importer: zxdg_importer_v2::ZxdgImporterV2 = bind(&dialog);
    let imported = importer.import_toplevel(handle, &dialog.queue.handle(), ());
    imported.set_parent_of(&dialog.surface);
    dialog.sync();
    dialog_on_top(&comp);

    // A click into the window focuses it, the dialog stays in view.
    click(&comp, "main");
    dialog_on_top(&comp);
}

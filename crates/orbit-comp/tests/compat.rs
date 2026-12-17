// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Protocols programs of other desktops look for.

mod common;

use common::*;
use wayland_client::delegate_noop;
use wayland_protocols::wp::{
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1,
    viewporter::client::{wp_viewport, wp_viewporter},
};

delegate_noop!(App: ignore wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1);
delegate_noop!(App: ignore wp_viewporter::WpViewporter);
delegate_noop!(App: ignore wp_viewport::WpViewport);

#[test]
fn the_usual_protocols_are_announced() {
    let comp = start("compat");
    let w = open_window(&comp, "look");
    for wanted in [
        "ext_data_control_manager_v1",
        "org_kde_kwin_server_decoration_manager",
        "wl_fixes",
        "wp_alpha_modifier_v1",
        "wp_content_type_manager_v1",
        "wp_pointer_warp_v1",
        "wp_single_pixel_buffer_manager_v1",
        "xdg_toplevel_tag_manager_v1",
        "xdg_wm_dialog_v1",
        "zwlr_data_control_manager_v1",
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        "zwp_pointer_gestures_v1",
        "zwp_tablet_manager_v2",
        "zxdg_exporter_v2",
        "zxdg_importer_v2",
    ] {
        assert!(
            w.app.globals.iter().any(|(_, i)| i == wanted),
            "{wanted} is missing"
        );
    }
}

/// Toolkits fill plain areas with a stretched buffer of one pixel.
#[test]
fn a_single_pixel_buffer_fills_a_window() {
    let comp = start("pixel");
    let w = open_window(&comp, "pixel");
    let qh = w.queue.handle();
    let name = |interface: &str| {
        w.app
            .globals
            .iter()
            .find(|(_, i)| i == interface)
            .map(|(n, _)| *n)
            .unwrap_or_else(|| panic!("no {interface}"))
    };
    let pixels: wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1 =
        w.registry
            .bind(name("wp_single_pixel_buffer_manager_v1"), 1, &qh, ());
    let viewporter: wp_viewporter::WpViewporter =
        w.registry.bind(name("wp_viewporter"), 1, &qh, ());
    let buffer = pixels.create_u32_rgba_buffer(u32::MAX, 0, 0, u32::MAX, &qh, ());
    let viewport = viewporter.get_viewport(&w.surface, &qh, ());
    viewport.set_destination(400, 300);
    w.surface.attach(Some(&buffer), 0, 0);
    w.surface.damage_buffer(0, 0, 1, 1);
    w.surface.commit();
    let mut w = w;
    w.sync();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let info = state(&comp).windows.into_iter().next();
    let info = info.unwrap_or_else(|| panic!("no window"));
    // Not the middle, where the pointer is.
    let (x, y) = (info.x + 50, info.y + 100);
    wait_pixel(&comp, x as u32, y as u32, [255, 0, 0], "red window");
}

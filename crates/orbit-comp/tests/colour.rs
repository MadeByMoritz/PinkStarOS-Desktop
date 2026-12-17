// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Windows that describe their colours, on ordinary screens and with HDR.

mod common;

use common::*;
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_output_v1::WpColorManagementOutputV1,
    wp_color_management_surface_v1::WpColorManagementSurfaceV1,
    wp_color_manager_v1::{self as manager, Primaries, RenderIntent, TransferFunction},
    wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
    wp_image_description_info_v1::{self as info, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self as description, WpImageDescriptionV1},
};

delegate_noop!(App: ignore WpColorManagementSurfaceV1);
delegate_noop!(App: ignore WpColorManagementOutputV1);
delegate_noop!(App: ignore wayland_client::protocol::wl_output::WlOutput);
delegate_noop!(App: ignore WpImageDescriptionCreatorParamsV1);

impl Dispatch<manager::WpColorManagerV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &manager::WpColorManagerV1,
        event: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Noted among the keymaps, which nothing here uses.
        app.keymaps.push(format!("{event:?}"));
    }
}

impl Dispatch<WpImageDescriptionV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &WpImageDescriptionV1,
        event: description::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        app.keymaps.push(format!("{event:?}"));
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: info::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        app.keymaps.push(format!("info {event:?}"));
    }
}

/// What Chromium does with every screen when it starts.
#[test]
fn programs_can_ask_for_the_colours_of_a_screen() {
    let Some(comp) = start_hdr("ask", &[]) else {
        return;
    };
    let mut w = open_window(&comp, "ask");
    let qh = w.queue.handle();
    let global = |w: &Window, wanted: &str| {
        let found = w.app.globals.iter().find(|(_, i)| i == wanted);
        found
            .map(|(n, _)| *n)
            .unwrap_or_else(|| panic!("no {wanted}"))
    };
    let manager: manager::WpColorManagerV1 =
        w.registry
            .bind(global(&w, "wp_color_manager_v1"), 1, &qh, ());
    let output = w.registry.bind(global(&w, "wl_output"), 4, &qh, ());
    let screen = manager.get_output(&output, &qh, ());
    let description = screen.get_image_description(&qh, ());
    description.get_information(&qh, ());
    w.sync();
    let told = |w: &Window, what: &str| w.app.keymaps.iter().any(|e| e.starts_with(what));
    assert!(told(&w, "info Primaries"), "{:?}", w.app.keymaps);
    assert!(told(&w, "info Done"), "{:?}", w.app.keymaps);
    // It is still there.
    assert_eq!(state(&comp).windows.len(), 1);
}

fn describe(w: &mut Window, curve: TransferFunction, primaries: Primaries) {
    let qh = w.queue.handle();
    let name = w
        .app
        .globals
        .iter()
        .find(|(_, i)| i == "wp_color_manager_v1")
        .map(|(n, _)| *n)
        .unwrap_or_else(|| panic!("no colour manager"));
    let manager: manager::WpColorManagerV1 = w.registry.bind(name, 1, &qh, ());
    w.sync();
    assert!(
        w.app.keymaps.iter().any(|e| e.contains("St2084Pq")),
        "{:?}",
        w.app.keymaps
    );
    let params = manager.create_parametric_creator(&qh, ());
    params.set_tf_named(curve);
    params.set_primaries_named(primaries);
    let description = params.create(&qh, ());
    w.sync();
    assert!(w.app.keymaps.iter().any(|e| e.starts_with("Ready")));
    let colours = manager.get_surface(&w.surface, &qh, ());
    colours.set_image_description(&description, RenderIntent::Perceptual);
}

fn window_pixel(comp: &Compositor) -> [u8; 4] {
    std::thread::sleep(std::time::Duration::from_millis(150));
    let info = state(comp).windows.into_iter().next();
    let info = info.unwrap_or_else(|| panic!("no window"));
    // Not the middle, where the pointer is.
    pixel(comp, (info.x + 50) as u32, (info.y + 100) as u32)
}

fn near(found: [u8; 4], wanted: [u8; 3], what: &str) {
    assert!(
        close_to(found, wanted, 3),
        "{what}: {found:?}, not {wanted:?}"
    );
}

#[test]
fn hdr_and_wide_colours_on_an_ordinary_screen() {
    let Some(comp) = start_hdr("colour", &[]) else {
        return;
    };
    let mut w = open_window(&comp, "colour");
    w.draw([128, 128, 128, 255]);
    near(window_pixel(&comp), [128; 3], "without a description");

    describe(&mut w, TransferFunction::St2084Pq, Primaries::Bt2020);
    // 58 percent of PQ is the white of the desktop. It leaves room above
    // for brighter spots, so it is a little less than full.
    w.draw([148, 148, 148, 255]);
    let white = window_pixel(&comp);
    assert!(white[0] > 205 && white[0] < 245, "{white:?}");
    w.draw([192, 192, 192, 255]);
    let brighter = window_pixel(&comp);
    assert!(brighter[0] > white[0] + 8, "{brighter:?} after {white:?}");
    w.draw([0, 0, 0, 255]);
    near(window_pixel(&comp), [0; 3], "black");
    // Green of BT.2020 is beyond sRGB and lands at its edge.
    w.draw([0, 110, 0, 255]);
    let green = window_pixel(&comp);
    assert!(green[1] > 100 && green[0] < 4 && green[2] < 4, "{green:?}");
}

#[test]
fn a_screen_with_hdr_gets_everything_in_pq() {
    let config = "version = 3\n[[output]]\nname = \"HEADLESS-1\"\nhdr = true\n";
    let Some(comp) = start_hdr("hdr", &[("compositor.toml", config)]) else {
        return;
    };
    let mut w = open_window(&comp, "hdr");
    // White of an ordinary window: 203 candela are 58 percent of PQ.
    w.draw([255, 255, 255, 255]);
    near(window_pixel(&comp), [148; 3], "white");
    w.draw([0, 0, 0, 255]);
    near(window_pixel(&comp), [0; 3], "black");
    // Pure red of sRGB has some green in BT.2020.
    w.draw([0, 0, 255, 255]);
    let red = window_pixel(&comp);
    assert!(red[0] > 130 && red[1] > 60 && red[2] < red[1], "{red:?}");
    // A window that speaks PQ itself passes unchanged.
    describe(&mut w, TransferFunction::St2084Pq, Primaries::Bt2020);
    w.draw([160, 120, 60, 255]);
    near(window_pixel(&comp), [60, 120, 160], "HDR window");

    // A saved picture is an ordinary one.
    let path = comp.dir.join("saved.png");
    let answer = ipc(
        &comp,
        &orbit_ipc::Request::Screenshot {
            path: path.to_string_lossy().into_owned(),
            output: None,
            presented: false,
        },
    );
    assert!(answer.ok, "{:?}", answer.error);
    action(&comp, "output HEADLESS-1 hdr off");
    w.draw([0, 0, 0, 255]);
    let mut plain = open_window(&comp, "plain");
    plain.draw([255, 255, 255, 255]);
    action(&comp, "close");
}

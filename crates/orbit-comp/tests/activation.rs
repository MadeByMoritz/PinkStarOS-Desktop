// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! xdg-activation: a background window may not steal the focus, it gets
//! the "urgent" mark instead; a token of the focused window lets it in.

mod common;

use common::*;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1};

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            app.globals.push((u32::MAX, format!("token:{token}")));
        }
    }
}

wayland_client::delegate_noop!(App: ignore xdg_activation_v1::XdgActivationV1);

fn activation(w: &mut Window) -> xdg_activation_v1::XdgActivationV1 {
    let qh = w.queue.handle();
    let name = w
        .app
        .globals
        .iter()
        .find(|(_, i)| i == "xdg_activation_v1")
        .map(|(n, _)| *n)
        .unwrap_or_else(|| panic!("no xdg_activation_v1"));
    w.registry.bind(name, 1, &qh, ())
}

fn token(w: &mut Window) -> String {
    let manager = activation(w);
    let qh = w.queue.handle();
    let t = manager.get_activation_token(&qh, ());
    t.set_surface(&w.surface);
    t.commit();
    w.wait_for("token", |a| {
        a.globals.iter().any(|(_, i)| i.starts_with("token:"))
    });
    let pos = w
        .app
        .globals
        .iter()
        .position(|(_, i)| i.starts_with("token:"))
        .unwrap_or_default();
    let (_, text) = w.app.globals.remove(pos);
    text.trim_start_matches("token:").to_owned()
}

#[test]
fn background_window_gets_attention_not_focus() {
    let comp = start("activation");
    let mut back = open_window(&comp, "back");
    back.draw([10, 10, 10, 255]);
    let mut front = open_window(&comp, "front");
    front.draw([20, 20, 20, 255]);
    front.wait_for("front focused", |a| a.keyboard_focus);
    let back_id = state(&comp)
        .windows
        .iter()
        .find(|w| w.app_id == "back")
        .map(|w| w.id)
        .unwrap_or_default();

    // Its own token: not allowed to take the focus.
    let own = token(&mut back);
    activation(&mut back).activate(own, &back.surface);
    back.sync();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let info = state(&comp);
    let b = info.windows.iter().find(|w| w.id == back_id).cloned();
    assert!(b.as_ref().is_some_and(|w| w.urgent && !w.focused), "{b:?}");

    // A token from the focused window (like a launcher) hands it over.
    let granted = token(&mut front);
    activation(&mut back).activate(granted, &back.surface);
    back.sync();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let b = state(&comp).windows.into_iter().find(|w| w.id == back_id);
    assert!(b.as_ref().is_some_and(|w| w.focused && !w.urgent), "{b:?}");
}

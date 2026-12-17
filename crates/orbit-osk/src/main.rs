// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-osk`: the keyboard at the lower edge of the desktop. The
//! compositor starts it with the setting and types what it sends.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

use orbit_i18n::tr;
use orbit_ipc::client::Client;
use orbit_ipc::{Action, Event, LayoutStep, Request};
use orbit_kit::geom::Size;
use orbit_kit::wayland::{
    self, Edges, KeyboardMode, Layer, Runtime, Window, WindowDesc, WindowKind,
};
use orbit_kit::widgets::Button;
use orbit_kit::{ActionKind, App, WidgetId};
use orbit_osk::{register_icons, Keyboard, Legends, Stroke};
use orbit_settings::{language, DesktopSettings, InputSettings, Store};

const NAMESPACE: &str = "orbit-osk";
/// Pause before the compositor is asked again.
const RETRY: Duration = Duration::from_secs(1);
const TAB_SIZE: Size = Size::new(132.0, 34.0);

/// Sends keys and actions to the compositor.
#[derive(Default)]
struct Link(Option<Client>);

impl Link {
    fn send(&mut self, request: &Request) {
        for _ in 0..2 {
            if self.0.is_none() {
                self.0 = orbit_ipc::socket_path().and_then(|p| Client::connect(&p).ok());
            }
            let Some(client) = &mut self.0 else { return };
            match client.request(request) {
                Ok(answer) => {
                    if let Some(e) = answer.error {
                        tracing::debug!("not typed: {e}");
                    }
                    return;
                }
                Err(_) => self.0 = None,
            }
        }
    }
}

/// Follows the active layout; `send` gets it at once and at every change.
fn follow_layout(send: impl Fn(u32) -> bool + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("layout".into())
        .spawn(move || loop {
            let client = orbit_ipc::socket_path().and_then(|p| Client::connect(&p).ok());
            if let Some(mut client) = client {
                let now = client
                    .request(&Request::State)
                    .ok()
                    .and_then(|r| r.data)
                    .and_then(|d| d.get("keyboard_layout")?.as_u64())
                    .and_then(|n| u32::try_from(n).ok());
                if now.is_some_and(|n| !send(n)) {
                    return;
                }
                if client.request(&Request::Subscribe).is_ok_and(|r| r.ok) {
                    while let Ok(event) = client.next_event() {
                        if let Event::KeyboardLayout { active } = event {
                            if !send(active) {
                                return;
                            }
                        }
                    }
                }
            }
            std::thread::sleep(RETRY);
        })
        .map(|_| ())
}

struct Osk {
    link: Link,
    /// The whole keyboard, or the button that brings it back.
    window: Option<(Window, WidgetId)>,
    layout: usize,
}

type Shared = Rc<RefCell<Osk>>;

/// Whether the setting still asks for the keyboard.
fn wanted() -> bool {
    Store::from_env()
        .load::<DesktopSettings>()
        .value
        .accessibility
        .screen_keyboard
}

fn keyboard_settings() -> orbit_settings::Keyboard {
    Store::from_env().load::<InputSettings>().value.keyboard
}

fn open(
    rt: &mut Runtime,
    osk: &Shared,
    size: Size,
    edges: Edges,
    zone: i32,
    build: &dyn Fn(&mut App) -> WidgetId,
) -> Result<(), wayland::Error> {
    if let Some((old, _)) = osk.borrow_mut().window.take() {
        rt.close_window(old);
    }
    let mut desc = WindowDesc::layer(NAMESPACE, size, Layer::Top, edges);
    if let WindowKind::Layer(layer) = &mut desc.kind {
        layer.keyboard = KeyboardMode::None;
        layer.exclusive_zone = zone;
    }
    let mut widget = None;
    let window = rt.open_window(desc, |app| {
        register_icons(app);
        widget = Some(build(app));
    })?;
    if let Some(widget) = widget {
        osk.borrow_mut().window = Some((window, widget));
    }
    let osk = Rc::clone(osk);
    rt.on_action(window, move |rt, action| {
        let result = if action.kind == ActionKind::Clicked {
            show(rt, &osk)
        } else {
            match Stroke::of(&action.kind) {
                Some(Stroke::Key { code, pressed }) => {
                    osk.borrow_mut().link.send(&Request::Key { code, pressed });
                    Ok(())
                }
                Some(Stroke::Layout) => {
                    osk.borrow_mut().link.send(&Request::Action {
                        action: Action::Layout(LayoutStep::Next).to_string(),
                    });
                    Ok(())
                }
                Some(Stroke::Hide) => hide(rt, &osk),
                None => Ok(()),
            }
        };
        if let Err(e) = result {
            tracing::error!("the keyboard is gone: {e}");
            rt.quit();
        }
    });
    Ok(())
}

/// The keyboard over the whole width; windows make room for it.
fn show(rt: &mut Runtime, osk: &Shared) -> Result<(), wayland::Error> {
    let size = Size::new(0.0, Keyboard::HEIGHT);
    let edges = Edges {
        left: true,
        right: true,
        bottom: true,
        top: false,
    };
    let legends = Legends::new(&keyboard_settings());
    let layout = osk.borrow().layout;
    open(rt, osk, size, edges, size.h as i32, &move |app| {
        let id = app.add(Keyboard::new(legends.clone()));
        app.set_root(id);
        app.with_widget::<Keyboard, _>(id, |k, cx| k.set_layout(cx, layout));
        id
    })
}

/// Only a small button in the corner.
fn hide(rt: &mut Runtime, osk: &Shared) -> Result<(), wayland::Error> {
    let edges = Edges {
        left: false,
        right: true,
        bottom: true,
        top: false,
    };
    open(rt, osk, TAB_SIZE, edges, 0, &|app| {
        let id = app.add(Button::new(tr("Tastatur")).icon("osk-hide"));
        app.set_root(id);
        id
    })
}

fn setup(rt: &mut Runtime) -> Result<(), wayland::Error> {
    orbit_look::follow(rt, |t| t)?;
    rt.stay_without_windows();
    let osk: Shared = Rc::new(RefCell::new(Osk {
        link: Link::default(),
        window: None,
        layout: 0,
    }));
    show(rt, &osk)?;
    let s = Rc::clone(&osk);
    let layouts = rt.channel(move |rt, layout: u32| {
        s.borrow_mut().layout = layout as usize;
        let window = s.borrow().window;
        if let Some((window, id)) = window {
            if let Some(app) = rt.ui(window) {
                app.with_widget::<Keyboard, _>(id, |k, cx| k.set_layout(cx, layout as usize));
            }
        }
    })?;
    follow_layout(move |l| layouts.send(l))
        .map_err(|e| wayland::Error::EventLoop(e.to_string()))?;
    match Store::from_env().watch() {
        Ok(watcher) => {
            let mut known = keyboard_settings();
            rt.add_fd(watcher, move |rt, w| {
                if w.dispatch().is_empty() {
                    return;
                }
                if !wanted() {
                    rt.quit();
                    return;
                }
                let now = keyboard_settings();
                if now == known {
                    return;
                }
                let legends = Legends::new(&now);
                known = now;
                let window = osk.borrow().window;
                if let Some(app) = window.and_then(|(w, _)| rt.ui(w)) {
                    if let Some((_, id)) = window {
                        app.with_widget::<Keyboard, _>(id, |k, cx| k.set_legends(cx, legends));
                    }
                }
            })?;
        }
        Err(e) => tracing::warn!("settings are not watched: {e}"),
    }
    Ok(())
}

fn main() -> ExitCode {
    orbit_cli::standard!();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    orbit_i18n::add_catalog(orbit_osk::CATALOG_EN);
    language::apply(&Store::from_env());
    match wayland::run(setup) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!(
                "{}: {e}",
                tr("Bildschirmtastatur konnte nicht gestartet werden")
            );
            ExitCode::FAILURE
        }
    }
}

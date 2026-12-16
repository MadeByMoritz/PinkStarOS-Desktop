// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The windows of a login view on every output, and what both programs do
//! the same way: the clock that ticks once a minute, the backdrop loaded
//! in the background, profile pictures, battery and network, and keys
//! typed on a screen without card.
//!
//! The first output gets the card and the bar; the others show the
//! background and the clock and pass typed keys on to the first.

use std::cell::RefCell;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pinkstar_kit::event::Event;
use pinkstar_kit::geom::Size;
use pinkstar_kit::wayland::{
    self, Edges, KeyboardMode, Layer, LayerDesc, Margins, Repeat, Runtime, Window, WindowDesc,
    WindowKind,
};
use pinkstar_kit::{App, WidgetId};
use pinkstar_system::{
    network::NetworkEvent, power::PowerEvent, Config, Event as SysEvent, System,
};

use crate::avatar::{self, Picture};
use crate::screen::{self, Effect, Screen, Spec};
use crate::status;
use crate::view::Backdrop;
use crate::{backdrop, clock, Flow};

/// What kind of surfaces cover the outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// ext-session-lock: the session is locked until `Runtime::unlock`.
    Lock,
    /// Full-screen layer surfaces above everything (greeter, previews).
    Overlay,
}

/// The view on all outputs.
pub struct Ui {
    pub primary: Window,
    pub screen: Screen,
    pub others: Vec<(Window, WidgetId)>,
    system: Option<System>,
    last_action: Instant,
}

pub type Shared = Rc<RefCell<Ui>>;

/// Called for every effect of the view.
pub type EffectFn = Rc<dyn Fn(&mut Runtime, &Shared, Effect)>;

fn desc(
    surface: Surface,
    output: Option<u32>,
    size: Size,
    primary: bool,
    app_id: &str,
) -> WindowDesc {
    let kind = match (surface, output) {
        (Surface::Lock, Some(output)) => WindowKind::Lock { output },
        _ => WindowKind::Layer(LayerDesc {
            layer: Layer::Overlay,
            anchor: Edges {
                top: true,
                bottom: true,
                left: true,
                right: true,
            },
            exclusive_zone: -1,
            keyboard: if primary {
                KeyboardMode::Exclusive
            } else {
                KeyboardMode::OnDemand
            },
            margin: Margins::default(),
            output,
            namespace: app_id.to_owned(),
        }),
    };
    WindowDesc {
        title: app_id.to_owned(),
        app_id: app_id.to_owned(),
        size,
        min_size: None,
        kind,
    }
}

/// Open the view on every output and start the flow.
pub fn open(
    rt: &mut Runtime,
    surface: Surface,
    app_id: &str,
    flow: Flow,
    spec: &Spec,
    effects: EffectFn,
) -> Result<Shared, wayland::Error> {
    let mut outputs: Vec<(Option<u32>, Size)> = rt
        .outputs()
        .into_iter()
        .map(|o| (Some(o.id), o.size))
        .collect();
    if outputs.is_empty() {
        if surface == Surface::Lock {
            return Err(wayland::Error::Missing("wl_output"));
        }
        outputs.push((None, Size::new(1280.0, 800.0)));
    }
    let mut screen = None;
    let (first_out, first_size) = outputs[0];
    let primary = rt.open_window(desc(surface, first_out, first_size, true, app_id), |app| {
        screen = Some(Screen::build(app, flow, spec));
    })?;
    let screen = screen.ok_or(wayland::Error::Frame)?;
    let mut others = Vec::new();
    for &(out, size) in outputs.iter().skip(1) {
        let mut root = None;
        let w = rt.open_window(desc(surface, out, size, false, app_id), |app| {
            root = Some(screen::build_plain(app));
        })?;
        if let Some(root) = root {
            others.push((w, root));
        }
    }
    let shared = Rc::new(RefCell::new(Ui {
        primary,
        screen,
        others: others.clone(),
        system: None,
        last_action: Instant::now(),
    }));

    let s = shared.clone();
    let fx = effects.clone();
    rt.on_action(primary, move |rt, action| {
        let out = {
            let mut ui = s.borrow_mut();
            ui.last_action = Instant::now();
            let Some(app) = rt.ui(primary) else {
                return;
            };
            ui.screen.action(app, &action)
        };
        for e in out {
            fx(rt, &s, e);
        }
    });
    for &(w, root) in &others {
        rt.on_action(w, move |rt, _| {
            let keys = rt
                .ui(w)
                .and_then(|app| app.with_widget::<Backdrop, _>(root, |b, _| b.take_keys()))
                .unwrap_or_default();
            for k in keys {
                rt.inject(primary, Event::Key(k));
            }
        });
    }
    for (w, root) in
        std::iter::once((primary, None)).chain(others.iter().map(|&(w, r)| (w, Some(r))))
    {
        let s = shared.clone();
        let mut loaded: Option<(u32, u32)> = None;
        rt.on_state(w, move |rt, state| {
            let Some(app) = rt.ui(w) else {
                return;
            };
            let scale = app.scale();
            let px = (
                (state.size.w * scale).round().max(1.0) as u32,
                (state.size.h * scale).round().max(1.0) as u32,
            );
            if loaded == Some(px) {
                return;
            }
            loaded = Some(px);
            let root = root.unwrap_or_else(|| s.borrow().screen.root());
            load_backdrop(rt, w, root, px);
        });
    }
    start_clock(rt, &shared)?;
    let first = {
        let mut ui = shared.borrow_mut();
        match rt.ui(primary) {
            Some(app) => ui.screen.start(app),
            None => Vec::new(),
        }
    };
    for e in first {
        effects(rt, &shared, e);
    }
    Ok(shared)
}

/// Run `f` on the screen and the app of the primary window.
pub fn with_screen<R>(
    rt: &mut Runtime,
    shared: &Shared,
    f: impl FnOnce(&mut Screen, &mut App) -> R,
) -> Option<R> {
    let mut ui = shared.borrow_mut();
    let primary = ui.primary;
    let app = rt.ui(primary)?;
    Some(f(&mut ui.screen, app))
}

fn load_backdrop(rt: &mut Runtime, w: Window, root: WidgetId, px: (u32, u32)) {
    let started = Instant::now();
    let work = move || {
        let aspect = f64::from(px.0) / f64::from(px.1.max(1));
        let source = pinkstar_settings::background::current_background(aspect);
        backdrop::load(&source, px)
    };
    let done = move |rt: &mut Runtime, result: Result<_, String>| match result {
        Ok(image) => {
            tracing::debug!(ms = started.elapsed().as_millis() as u64, "backdrop ready");
            if let Some(app) = rt.ui(w) {
                screen::set_backdrop(app, root, image);
            }
        }
        Err(e) => tracing::warn!(error = %e, "no background, using the gradient"),
    };
    if let Err(e) = rt.spawn(work, done) {
        tracing::warn!(error = %e, "cannot load the background");
    }
}

fn start_clock(rt: &mut Runtime, shared: &Shared) -> Result<(), wayland::Error> {
    let s = shared.clone();
    rt.add_timer(clock::next_tick(), move |rt| {
        let (primary, root, others) = {
            let ui = s.borrow();
            (ui.primary, ui.screen.root(), ui.others.clone())
        };
        for (w, root) in std::iter::once((primary, root)).chain(others) {
            if let Some(app) = rt.ui(w) {
                screen::update_clock(app, root);
            }
        }
        Repeat::After(clock::next_tick())
    })?;
    Ok(())
}

/// Keep the widget tree on the Wayland loop. Only the result crosses
/// threads, so the callback can hold a local reference to the UI.
pub fn load_async<T: Send + 'static>(
    rt: &mut Runtime,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnMut(&mut Runtime, T) + 'static,
) -> Result<(), wayland::Error> {
    let tx = rt.channel(done)?;
    std::thread::Builder::new()
        .name("pinkstar-avatars".into())
        .spawn(move || {
            tx.send(work());
        })
        .map(|_| ())
        .map_err(|e| wayland::Error::EventLoop(e.to_string()))
}

/// Decode profile pictures off the loop: `(user index, path)`.
pub fn load_pictures(rt: &mut Runtime, shared: &Shared, files: Vec<(usize, PathBuf)>) {
    if files.is_empty() {
        return;
    }
    let s = shared.clone();
    let work = move || {
        files
            .into_iter()
            .filter_map(|(i, path)| match Picture::load(&path) {
                Ok(p) => Some((i, p)),
                Err(e) => {
                    tracing::warn!(error = %e, "cannot read a profile picture");
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let done = move |rt: &mut Runtime, pictures: Vec<(usize, Picture)>| {
        with_screen(rt, &s, |screen, app| {
            for (i, p) in pictures {
                screen.set_picture(app, i, p);
            }
        });
    };
    if let Err(e) = load_async(rt, work, done) {
        tracing::warn!(error = %e, "cannot load profile pictures");
    }
}

/// The picture file of a user: their own, else an installed default.
pub fn picture_path(icon: Option<&PathBuf>, avatar: &str) -> Option<PathBuf> {
    icon.filter(|p| p.is_file())
        .cloned()
        .or_else(|| avatar::installed_default(avatar))
}

/// Show battery and network from the system bus.
pub fn watch_system(rt: &mut Runtime, shared: &Shared) {
    let config = Config {
        backlight: false,
        backlight_uevents: false,
        bluetooth: false,
        audio: None,
        time: false,
        notifications: None,
        tray: None,
        session_bus: pinkstar_system::Bus::None,
        ..Config::default()
    };
    let (system, events) = match System::start(config) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "no system services, no battery and network symbols");
            return;
        }
    };
    let fd = match events.as_fd().try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => {
            tracing::warn!(error = %e, "cannot watch the system services");
            return;
        }
    };
    let s = shared.clone();
    let added = rt.add_fd(fd, move |rt, _| {
        for event in events.drain() {
            match event {
                SysEvent::Power(PowerEvent::Changed(state)) => {
                    let b = status::battery(&state);
                    with_screen(rt, &s, |screen, app| screen.set_battery(app, b));
                }
                SysEvent::Network(NetworkEvent::Changed(state)) => {
                    let n = status::network(&state);
                    with_screen(rt, &s, |screen, app| screen.set_network(app, n));
                }
                _ => {}
            }
        }
    });
    if let Err(e) = added {
        tracing::warn!(error = %e, "cannot watch the system services");
        return;
    }
    shared.borrow_mut().system = Some(system);
}

/// When the user last did something on any of the screens.
pub fn last_input(rt: &mut Runtime, shared: &Shared) -> Instant {
    let (primary, root, others, mut last) = {
        let ui = shared.borrow();
        (
            ui.primary,
            ui.screen.root(),
            ui.others.clone(),
            ui.last_action,
        )
    };
    for (w, root) in std::iter::once((primary, root)).chain(others) {
        if let Some(t) = rt
            .ui(w)
            .and_then(|app| app.widget::<Backdrop>(root).and_then(Backdrop::last_input))
        {
            last = last.max(t);
        }
    }
    last
}

/// Call `blank` once the screens were left alone for `after`, and again
/// after every new spell of input followed by `after` of quiet. One timer,
/// set to the next possible deadline; no periodic wake-ups while busy
/// beyond one per `after`.
pub fn on_idle(
    rt: &mut Runtime,
    shared: &Shared,
    after: Duration,
    blank: impl Fn(&mut Runtime) + 'static,
) {
    let s = shared.clone();
    let mut blanked_for: Option<Instant> = None;
    let added = rt.add_timer(after, move |rt| {
        let last = last_input(rt, &s);
        let idle = last.elapsed();
        if idle >= after {
            if blanked_for != Some(last) {
                blanked_for = Some(last);
                blank(rt);
            }
            Repeat::After(after)
        } else {
            Repeat::After(after - idle)
        }
    });
    if let Err(e) = added {
        tracing::warn!(error = %e, "no screen blanking");
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-panel`: the panel at the bottom of the screen with the start
//! menu, status popups, logout and run dialogs, all in one process.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Instant;

use pinkstar_kit::wayland::{self, Repeat, Runtime, SourceId, Window};
use pinkstar_settings::{language, Store};
use pinkstar_shell::live::{self, BridgeWriter, IpcMessage, LiveBackend};
use pinkstar_shell::model::start::StartModel;
use pinkstar_shell::panel::Panel;
use pinkstar_shell::setup::{panel_settings, Startup};
use pinkstar_shell::surface::{SurfaceId, Surfaces};
use pinkstar_shell::ui::common::shell_theme;
use pinkstar_shell::wayland::{Host, Windows};
use pinkstar_system::{Config, System};
use pinkstar_xdg::{AppIndex, BaseDirs};

struct State {
    panel: Panel,
    windows: Windows,
    index: AppIndex,
    clock: Option<(Instant, SourceId)>,
}

type Shared = Rc<RefCell<State>>;

/// Run `f` on the panel with a host for this callback, then hook up new
/// surfaces, keep the program list fresh and arm the clock.
fn with(rt: &mut Runtime, st: &Shared, f: impl FnOnce(&mut Panel, &mut Host<'_>)) {
    let (fresh, deadline) = {
        let mut guard = st.borrow_mut();
        let state = &mut *guard;
        let was_open = state.windows.window(SurfaceId::StartMenu).is_some();
        {
            let mut host = Host {
                rt: &mut *rt,
                windows: &mut state.windows,
            };
            f(&mut state.panel, &mut host);
            let now_open = host.is_shown(SurfaceId::StartMenu);
            if now_open && !was_open && state.index.reload_if_stale() {
                let visible = StartModel::entries_of(&state.index);
                let all = state.index.all().to_vec();
                state.panel.set_entries(&mut host, visible, all);
            }
        }
        (state.windows.take_fresh(), state.panel.next_deadline())
    };
    for (id, w) in fresh {
        hook(rt, st, id, w);
    }
    arm_clock(rt, st, deadline);
}

fn hook(rt: &mut Runtime, st: &Shared, id: SurfaceId, w: Window) {
    let s = Rc::clone(st);
    rt.on_action(w, move |rt, a| with(rt, &s, |p, h| p.action(h, id, a)));
    let s = Rc::clone(st);
    rt.on_close(w, move |rt| {
        s.borrow_mut().windows.closed(w);
        if id == SurfaceId::Panel {
            reopen(rt, &s);
        }
    });
    if id == SurfaceId::StartMenu {
        // The compositor takes the keyboard from the menu when the user
        // clicks elsewhere. Wait for the rest of that input batch first: a
        // click on the orb closes the menu itself, and focus that moved to
        // another surface of ours (the search field, a dialog) keeps it.
        let s = Rc::clone(st);
        rt.on_focus(w, move |rt, focused| {
            if focused {
                return;
            }
            let s = Rc::clone(&s);
            let armed = rt.add_timer(std::time::Duration::ZERO, move |rt| {
                if rt.keyboard_focus().is_none() {
                    with(rt, &s, |p, h| p.dismiss_all(h));
                }
                Repeat::Stop
            });
            if let Err(e) = armed {
                tracing::warn!(error = %e, "start menu does not follow the focus");
            }
        });
    }
}

/// How long the compositor gets to sort its screens.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(250);

/// The screen with the bar is gone, or another one is the main screen now:
/// the bar comes back where it belongs.
fn reopen(rt: &mut Runtime, st: &Shared) {
    let s = Rc::clone(st);
    let armed = rt.add_timer(SETTLE, move |rt| {
        with(rt, &s, |p, h| {
            if h.is_shown(SurfaceId::Panel) {
                return;
            }
            p.dismiss_all(h);
            p.show(h);
        });
        if s.borrow().windows.window(SurfaceId::Panel).is_some() {
            Repeat::Stop
        } else {
            // No screen at all right now.
            Repeat::After(SETTLE)
        }
    });
    if let Err(e) = armed {
        tracing::error!(error = %e, "the bar does not come back");
    }
}

fn arm_clock(rt: &mut Runtime, st: &Shared, deadline: Option<Instant>) {
    let Some(deadline) = deadline else {
        return;
    };
    if st.borrow().clock.is_some_and(|(d, _)| d == deadline) {
        return;
    }
    if let Some((_, old)) = st.borrow_mut().clock.take() {
        rt.remove_source(old);
    }
    let s = Rc::clone(st);
    let after = deadline.saturating_duration_since(Instant::now());
    match rt.add_timer(after, move |rt| {
        s.borrow_mut().clock = None;
        with(rt, &s, |p, h| p.tick(h, Instant::now()));
        Repeat::Stop
    }) {
        Ok(id) => st.borrow_mut().clock = Some((deadline, id)),
        Err(e) => tracing::warn!(error = %e, "no clock timer"),
    }
}

fn setup(rt: &mut Runtime, start: Startup) -> Result<(), wayland::Error> {
    let config = Config {
        notifications: None,
        ..Config::default()
    };
    let (system, events) =
        System::start(config).map_err(|e| wayland::Error::EventLoop(e.to_string()))?;
    let system = Rc::new(system);
    rt.set_theme(shell_theme(start.settings.animations));
    rt.stay_without_windows();
    let bridge = BridgeWriter::default();
    let terminal = pinkstar_xdg::launch::default_terminal(&start.env);
    let backend = LiveBackend::new(
        Rc::clone(&system),
        bridge.clone(),
        start.env.clone(),
        terminal,
    );
    let cast = backend.cast_listener();
    let mut panel = start.panel(Box::new(backend), &start.base);
    panel.set_user_source(Box::new(pinkstar_shell::user::current_user));
    let store = Store::from_base(&start.base);
    let st: Shared = Rc::new(RefCell::new(State {
        panel,
        windows: Windows::default(),
        index: start.index,
        clock: None,
    }));
    let sys = Rc::clone(&system);
    with(rt, &st, |p, h| {
        p.show(h);
        p.set_system(
            h,
            sys.power().state(),
            sys.network().state(),
            sys.audio().state(),
            sys.bluetooth().state(),
            sys.backlight().state(),
            sys.tray().state(),
        );
        if let Some(state) = live::compositor_state() {
            p.set_compositor_state(h, state);
        }
    });
    let s = Rc::clone(&st);
    rt.add_fd(events, move |rt, events| {
        let list = events.drain();
        with(rt, &s, |p, h| {
            for e in list {
                p.system_event(h, e);
            }
        });
    })?;
    let s = Rc::clone(&st);
    let ipc = rt.channel(move |rt, m: IpcMessage| {
        with(rt, &s, |p, h| match m {
            IpcMessage::Connected(Some(state)) => p.set_compositor_state(h, state),
            IpcMessage::Connected(None) => {}
            IpcMessage::Event(e) => p.compositor_event(h, &e),
        });
    })?;
    live::follow_compositor(move |m| ipc.send(m));
    let s = Rc::clone(&st);
    let notes =
        rt.channel(move |rt, summary| with(rt, &s, |p, h| p.set_notifications(h, summary)))?;
    let s = Rc::clone(&st);
    let casts = rt.channel(move |rt, e| with(rt, &s, |p, h| p.cast_event(h, e)))?;
    cast.set(move |e| casts.send(e));
    live::follow_notifyd(bridge, move |summary| notes.send(summary));
    match store.watch() {
        Ok(watcher) => {
            let s = Rc::clone(&st);
            rt.add_fd(watcher, move |rt, w| {
                if !w.dispatch().is_empty() {
                    let settings = panel_settings(&store);
                    with(rt, &s, |p, h| p.set_settings(h, settings));
                    follow_language(rt, &s, &store);
                }
            })?;
        }
        Err(e) => tracing::warn!(error = %e, "settings are not watched"),
    }
    Ok(())
}

/// Change the language with the settings: the panel, the names of the
/// programs, and what programs started from now on are told.
fn follow_language(rt: &mut Runtime, st: &Shared, store: &Store) {
    if !language::apply(store) {
        return;
    }
    let env = language::environment(store);
    let wanted = env
        .get_str(language::VARIABLE)
        .unwrap_or_default()
        .to_owned();
    // Services started over D-Bus take it from there. The bus may take its
    // time, the panel has none.
    let told = std::thread::Builder::new()
        .name("pinkstar-language".into())
        .spawn(move || {
            if let Some(bus) = pinkstar_session::bus::Bus::connect() {
                bus.export(&[(language::VARIABLE.to_owned(), wanted)]);
            }
        });
    if let Err(e) = told {
        tracing::warn!(error = %e, "services keep their language");
    }
    let (visible, all) = {
        let mut state = st.borrow_mut();
        state.index = AppIndex::load(&BaseDirs::from_process(), &env);
        (
            StartModel::entries_of(&state.index),
            state.index.all().to_vec(),
        )
    };
    with(rt, st, |p, h| p.language_changed(h, visible, all, env));
}

fn main() -> ExitCode {
    live::init_logging();
    pinkstar_i18n::add_catalog(pinkstar_shell::CATALOG_EN);
    let start = Startup::load();
    match wayland::run(|rt| setup(rt, start)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "panel ended");
            ExitCode::FAILURE
        }
    }
}

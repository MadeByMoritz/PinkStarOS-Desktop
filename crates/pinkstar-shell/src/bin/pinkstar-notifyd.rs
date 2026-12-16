// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-notifyd`: the notification server with its popups in the top
//! right corner, the on-screen display, and the link the panel's bell uses.

use std::cell::RefCell;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pinkstar_kit::wayland::{self, Repeat, Runtime, SourceId, Window};
use pinkstar_settings::{language, DesktopSettings, Store};
use pinkstar_shell::bridge::{self, LineBuffer};
use pinkstar_shell::live::{self, IpcMessage, LiveServer};
use pinkstar_shell::notifyd::Notifyd;
use pinkstar_shell::surface::SurfaceId;
use pinkstar_shell::ui::common::shell_theme;
use pinkstar_shell::wayland::{Host, Windows};
use pinkstar_system::notifications::{NotificationEvent, ServerConfig};
use pinkstar_system::{Config, Event, System};
use pinkstar_xdg::BaseDirs;

/// How long the panel's own volume changes keep the OSD quiet.
const QUIET: Duration = Duration::from_millis(800);

struct State {
    d: Notifyd,
    windows: Windows,
    clients: Vec<UnixStream>,
    timer: Option<(Instant, SourceId)>,
    store: Store,
}

type Shared = Rc<RefCell<State>>;

fn with(rt: &mut Runtime, st: &Shared, f: impl FnOnce(&mut Notifyd, &mut Host<'_>)) {
    let (fresh, deadline) = {
        let mut guard = st.borrow_mut();
        let state = &mut *guard;
        let deadline = {
            let mut host = Host {
                rt: &mut *rt,
                windows: &mut state.windows,
            };
            f(&mut state.d, &mut host);
            state.d.tick(&mut host, Instant::now())
        };
        (state.windows.take_fresh(), deadline)
    };
    for (id, w) in fresh {
        hook(rt, st, id, w);
    }
    arm(rt, st, deadline);
}

fn hook(rt: &mut Runtime, st: &Shared, id: SurfaceId, w: Window) {
    if id == SurfaceId::Notifications {
        let s = Rc::clone(st);
        rt.on_action(w, move |rt, a| {
            with(rt, &s, |d, h| d.action(h, a, Instant::now()))
        });
    }
    let s = Rc::clone(st);
    rt.on_close(w, move |_| s.borrow_mut().windows.closed(w));
}

fn arm(rt: &mut Runtime, st: &Shared, deadline: Option<Instant>) {
    let current = st.borrow().timer.map(|(d, _)| d);
    if current == deadline {
        return;
    }
    if let Some((_, old)) = st.borrow_mut().timer.take() {
        rt.remove_source(old);
    }
    let Some(deadline) = deadline else {
        return;
    };
    let s = Rc::clone(st);
    let after = deadline.saturating_duration_since(Instant::now());
    match rt.add_timer(after, move |rt| {
        s.borrow_mut().timer = None;
        with(rt, &s, |_, _| {});
        Repeat::Stop
    }) {
        Ok(id) => st.borrow_mut().timer = Some((deadline, id)),
        Err(e) => tracing::warn!(error = %e, "no timer"),
    }
}

/// Send the current summary to every panel; broken links are dropped.
fn broadcast(st: &Shared) {
    let mut guard = st.borrow_mut();
    let state = &mut *guard;
    let Some(line) = bridge::encode(&bridge::Message::Summary(state.d.summary())) else {
        return;
    };
    state
        .clients
        .retain_mut(|c| c.write_all(line.as_bytes()).is_ok());
}

fn request(rt: &mut Runtime, st: &Shared, r: bridge::Request, stream: &UnixStream) {
    match r {
        bridge::Request::Subscribe => {
            if let Ok(c) = stream.try_clone() {
                st.borrow_mut().clients.push(c);
            }
            broadcast(st);
        }
        bridge::Request::Clear => st.borrow_mut().d.server_mut().clear_history(),
        bridge::Request::DoNotDisturb { on } => {
            let mut guard = st.borrow_mut();
            guard.d.server_mut().set_do_not_disturb(on);
            if let Err(e) = guard
                .store
                .update::<DesktopSettings>(|s| s.notifications.do_not_disturb = on)
            {
                tracing::warn!(error = %e, "do not disturb not saved");
            }
        }
        bridge::Request::Dismiss { id } => st.borrow_mut().d.server_mut().dismiss(id),
        bridge::Request::Invoke { id, key } => st.borrow_mut().d.server_mut().invoke(id, &key),
        bridge::Request::QuietOsd => {
            st.borrow_mut().d.osd_mut().quiet(Instant::now() + QUIET);
        }
    }
    let _ = rt;
}

fn serve(rt: &mut Runtime, st: &Shared) -> Result<(), wayland::Error> {
    let Some(path) = live::bridge_socket() else {
        tracing::warn!("no runtime directory, the panel's bell stays empty");
        return Ok(());
    };
    // A socket file nobody listens on is left over from a crash.
    if path.exists() && UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(error = %e, "bridge socket busy");
            return Ok(());
        }
    };
    listener
        .set_nonblocking(true)
        .map_err(|e| wayland::Error::EventLoop(e.to_string()))?;
    let s = Rc::clone(st);
    rt.add_fd(listener, move |rt, l| {
        while let Ok((stream, _)) = l.accept() {
            if stream.set_nonblocking(true).is_err() {
                continue;
            }
            let s2 = Rc::clone(&s);
            let mut buf = LineBuffer::default();
            let added = rt.add_fd(stream, move |rt, stream| {
                let mut chunk = [0u8; 4096];
                loop {
                    match stream.read(&mut chunk) {
                        Ok(0) => return,
                        Ok(n) => {
                            let Some(lines) = buf.push(&chunk[..n]) else {
                                return;
                            };
                            for line in lines {
                                if let Some(r) = bridge::decode::<bridge::Request>(&line) {
                                    request(rt, &s2, r, stream);
                                }
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                        Err(_) => return,
                    }
                }
            });
            if let Err(e) = added {
                tracing::warn!(error = %e, "bridge client dropped");
            }
        }
    })?;
    Ok(())
}

fn setup(rt: &mut Runtime) -> Result<(), wayland::Error> {
    let base = BaseDirs::from_process();
    let store = Store::from_base(&base);
    let settings: DesktopSettings = store.load().value;
    language::apply(&store);
    let config = Config {
        power: false,
        network: false,
        bluetooth: false,
        time: false,
        tray: None,
        notifications: Some(ServerConfig {
            do_not_disturb: settings.notifications.do_not_disturb,
            default_timeout: Duration::from_secs(u64::from(
                settings.notifications.timeout_seconds.max(1),
            )),
            ..ServerConfig::default()
        }),
        ..Config::default()
    };
    // Popups and the OSD come and go; the service stays.
    rt.stay_without_windows();
    let (system, events) =
        System::start(config).map_err(|e| wayland::Error::EventLoop(e.to_string()))?;
    let system = Rc::new(system);
    let animations = settings.appearance.animations;
    rt.set_theme(shell_theme(animations));
    let d = Notifyd::new(Box::new(LiveServer(Rc::clone(&system))), &base, animations);
    let st: Shared = Rc::new(RefCell::new(State {
        d,
        windows: Windows::default(),
        clients: Vec::new(),
        timer: None,
        store,
    }));
    // Prime the OSD with the current levels; only changes show.
    let (audio, light) = (system.audio().state(), system.backlight().state());
    with(rt, &st, |d, h| {
        let now = Instant::now();
        d.system_event(h, &Event::Audio(audio), now);
        d.system_event(h, &Event::Backlight(light), now);
    });
    let s = Rc::clone(&st);
    rt.add_fd(events, move |rt, events| {
        let list = events.drain();
        let mut changed = false;
        with(rt, &s, |d, h| {
            let now = Instant::now();
            for e in list {
                match e {
                    Event::Notifications(n) => {
                        changed |= matches!(n, NotificationEvent::Changed(_));
                        d.notification_event(h, n, now);
                    }
                    other => d.system_event(h, &other, now),
                }
            }
        });
        if changed {
            broadcast(&s);
        }
    })?;
    let s = Rc::clone(&st);
    let sys = Rc::clone(&system);
    let ipc = rt.channel(move |rt, m: IpcMessage| {
        if let IpcMessage::Event(pinkstar_ipc::Event::Custom { name }) = m {
            // The media keys arrive as compositor events. Changing the
            // level is all that is needed: the OSD follows the system.
            if !media_key(&sys, &name) {
                with(rt, &s, |d, h| d.compositor_event(h, &name, Instant::now()));
            }
        }
    })?;
    live::follow_compositor(move |m| ipc.send(m));
    // The popups are short-lived: the next one speaks the new language.
    let store = Store::from_base(&base);
    match store.watch() {
        Ok(watcher) => {
            rt.add_fd(watcher, move |_, w| {
                if !w.dispatch().is_empty() {
                    language::apply(&store);
                }
            })?;
        }
        Err(e) => tracing::warn!(error = %e, "settings are not watched"),
    }
    serve(rt, &st)?;
    let _ = SurfaceId::Osd;
    Ok(())
}

/// Step of one press of a volume or brightness key.
const LEVEL_STEP: f64 = 0.05;

/// Apply a media key event; `false` when `name` is something else.
fn media_key(system: &System, name: &str) -> bool {
    let audio = system.audio();
    let state = audio.state();
    match name {
        "volume-up" | "volume-down" => {
            if let Some(out) = state.output() {
                let step = if name == "volume-up" {
                    LEVEL_STEP
                } else {
                    -LEVEL_STEP
                };
                if out.muted && step > 0.0 {
                    audio.set_output_mute(false);
                }
                audio.set_output_volume((out.volume + step).clamp(0.0, 1.0));
            }
        }
        "volume-mute" => {
            if let Some(out) = state.output() {
                audio.set_output_mute(!out.muted);
            }
        }
        "mic-mute" => {
            if let Some(input) = state.input() {
                audio.set_input_mute(!input.muted);
            }
        }
        "brightness-up" | "brightness-down" => {
            let light = system.backlight();
            if let Some(now) = light.state().primary().map(|d| d.fraction()) {
                let step = if name == "brightness-up" {
                    LEVEL_STEP
                } else {
                    -LEVEL_STEP
                };
                // Never go fully dark: the screen would be unusable.
                light.set_fraction((now + step).clamp(LEVEL_STEP, 1.0));
            }
        }
        _ => return false,
    }
    true
}

fn main() -> ExitCode {
    live::init_logging();
    pinkstar_i18n::add_catalog(pinkstar_shell::CATALOG_EN);
    match wayland::run(setup) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "notifyd ended");
            ExitCode::FAILURE
        }
    }
}

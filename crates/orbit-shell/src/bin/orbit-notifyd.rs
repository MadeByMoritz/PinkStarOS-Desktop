// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-notifyd`: the notification server with its popups in the top
//! right corner, the on-screen display, and the link the panel's bell uses.

use std::cell::RefCell;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use orbit_kit::wayland::{self, Repeat, Runtime, SourceId, Window};
use orbit_settings::{language, DesktopSettings, Notifications, Store};
use orbit_shell::bridge::{self, LineBuffer};
use orbit_shell::chime::{Chime, Sound};
use orbit_shell::live::{self, IpcMessage, LiveServer};
use orbit_shell::model::clock::LocalTime;
use orbit_shell::notifyd::Notifyd;
use orbit_shell::surface::SurfaceId;
use orbit_shell::ui::common::shine_through;
use orbit_shell::wayland::{Host, Windows};
use orbit_system::notifications::{Notification, NotificationEvent, ServerConfig, Urgency};
use orbit_system::{Config, Event, System};
use orbit_xdg::{AppIndex, BaseDirs, Env};

/// How long the panel's own volume changes keep the OSD quiet.
const QUIET: Duration = Duration::from_millis(800);

struct State {
    d: Notifyd,
    windows: Windows,
    clients: Vec<UnixStream>,
    timer: Option<(Instant, SourceId)>,
    store: Store,
    settings: DesktopSettings,
    /// Whether the quiet hours were on when last looked at.
    quiet: bool,
    chime: Chime,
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
    let quiet = quiet_now(&settings.notifications);
    let config = Config {
        power: false,
        network: false,
        bluetooth: false,
        time: false,
        tray: None,
        notifications: Some(ServerConfig {
            do_not_disturb: settings.notifications.do_not_disturb || quiet,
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
    orbit_look::follow(rt, shine_through)?;
    let mut d = Notifyd::new(Box::new(LiveServer(Rc::clone(&system))), &base, animations);
    d.set_panel_height(settings.panel.height);
    let st: Shared = Rc::new(RefCell::new(State {
        d,
        windows: Windows::default(),
        clients: Vec::new(),
        timer: None,
        store,
        settings: settings.clone(),
        quiet,
        chime: Chime::new(),
    }));
    system
        .notifications()
        .set_muted(muted_keys(&base, &settings.notifications));
    let s = Rc::clone(&st);
    let sys = Rc::clone(&system);
    rt.add_timer(MINUTE, move |_| {
        look_at_the_clock(&s, &sys);
        Repeat::After(MINUTE)
    })?;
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
        let mut news = Vec::new();
        with(rt, &s, |d, h| {
            let now = Instant::now();
            for e in list {
                match e {
                    Event::Notifications(n) => {
                        changed |= matches!(n, NotificationEvent::Changed(_));
                        if let NotificationEvent::Arrived {
                            notification,
                            popup: true,
                        } = &n
                        {
                            news.push(notification.clone());
                        }
                        d.notification_event(h, n, now);
                    }
                    other => d.system_event(h, &other, now),
                }
            }
        });
        if changed {
            broadcast(&s);
        }
        for n in &news {
            announce(&s.borrow(), n);
            let body =
                orbit_shell::model::markup::plain(&orbit_shell::model::markup::parse(&n.body));
            rt.say([n.app_name.as_str(), &n.summary, &body].join(", "));
        }
    })?;
    let s = Rc::clone(&st);
    let sys = Rc::clone(&system);
    let ipc = rt.channel(move |rt, m: IpcMessage| {
        if matches!(m, IpcMessage::Event(orbit_ipc::Event::Bell)) {
            let state = s.borrow();
            if state.settings.sounds.bell {
                state.chime.play(Sound::Bell, state.settings.sounds.volume);
            }
        } else if let IpcMessage::Event(orbit_ipc::Event::Custom { name }) = m {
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
            let s = Rc::clone(&st);
            let sys = Rc::clone(&system);
            rt.add_fd(watcher, move |_, w| {
                if !w.dispatch().is_empty() {
                    language::apply(&store);
                    let next: DesktopSettings = store.load().value;
                    follow(&s, &sys, &base, next);
                }
            })?;
        }
        Err(e) => tracing::warn!(error = %e, "settings are not watched"),
    }
    serve(rt, &st)?;
    let _ = SurfaceId::Osd;
    Ok(())
}

const MINUTE: Duration = Duration::from_secs(60);

/// Whether the quiet hours are on.
fn quiet_now(n: &Notifications) -> bool {
    LocalTime::now()
        .and_then(|t| n.quiet(t.hour * 60 + t.minute))
        .is_some_and(|(quiet, _)| quiet)
}

/// Switches do not disturb when the quiet hours begin or end. In between
/// the user may switch it as they like. A timer that counts the time until
/// then would stand still while the machine sleeps.
fn look_at_the_clock(st: &Shared, system: &System) {
    let mut state = st.borrow_mut();
    let quiet = quiet_now(&state.settings.notifications);
    if quiet != state.quiet {
        state.quiet = quiet;
        let on = quiet || state.settings.notifications.do_not_disturb;
        system.notifications().set_do_not_disturb(on);
    }
}

/// The names muted programs give themselves: that of their desktop file or
/// the one people see.
fn muted_keys(base: &BaseDirs, n: &Notifications) -> Vec<String> {
    let mut keys = n.muted.clone();
    if !keys.is_empty() {
        let index = AppIndex::load(base, &Env::from_process());
        for entry in index.all() {
            let id = entry.id.as_deref().unwrap_or_default();
            if n.is_muted(id.strip_suffix(".desktop").unwrap_or(id)) {
                keys.push(entry.name.clone());
            }
        }
    }
    keys
}

/// Applies changed settings.
fn follow(st: &Shared, system: &System, base: &BaseDirs, next: DesktopSettings) {
    let mut state = st.borrow_mut();
    let old = std::mem::replace(&mut state.settings, next);
    let (old, new) = (&old.notifications, &state.settings.notifications);
    let server = system.notifications();
    if old.timeout_seconds != new.timeout_seconds {
        server.set_default_timeout(Duration::from_secs(u64::from(new.timeout_seconds)));
    }
    if old.muted != new.muted {
        server.set_muted(muted_keys(base, new));
    }
    let hours = |n: &Notifications| (n.quiet_hours, n.quiet_from.clone(), n.quiet_until.clone());
    if hours(old) != hours(new) {
        let quiet = quiet_now(new);
        server.set_do_not_disturb(quiet || new.do_not_disturb);
        state.quiet = quiet;
    } else if old.do_not_disturb != new.do_not_disturb {
        // Also within the quiet hours the user has the last word.
        server.set_do_not_disturb(new.do_not_disturb);
    }
    let animations = state.settings.appearance.animations;
    state.d.set_animations(animations);
    let height = state.settings.panel.height;
    state.d.set_panel_height(height);
}

/// Makes a notification heard, and seen by who cannot hear it.
fn announce(state: &State, n: &Notification) {
    if state.settings.accessibility.flash {
        flash();
    }
    let sounds = &state.settings.sounds;
    if !sounds.notifications || n.suppress_sound {
        return;
    }
    let sound = match &n.sound_file {
        Some(file) => Sound::File(orbit_xdg::uri::uri_to_path(file).unwrap_or_else(|| file.into())),
        None if n.urgency == Urgency::Critical => Sound::Critical,
        None => Sound::Message,
    };
    state.chime.play(sound, sounds.volume);
}

/// Lights the screens up.
fn flash() {
    let request = orbit_ipc::Request::Action {
        action: "flash".into(),
    };
    let sent = orbit_ipc::socket_path()
        .ok_or_else(|| std::io::ErrorKind::NotFound.into())
        .and_then(|path| orbit_ipc::client::Client::connect(&path))
        .and_then(|mut c| c.request(&request));
    if let Err(e) = sent {
        tracing::debug!(error = %e, "the screens do not light up");
    }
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
    orbit_cli::standard!();
    live::init_logging();
    orbit_i18n::add_catalog(orbit_shell::CATALOG_EN);
    match wayland::run(setup) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "notifyd ended");
            ExitCode::FAILURE
        }
    }
}

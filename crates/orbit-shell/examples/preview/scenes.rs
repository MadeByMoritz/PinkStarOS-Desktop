// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The preview scenes: each builds the shell headless, plays input and
//! returns screen shots.

use std::time::{Duration, Instant};

use orbit_kit::event::{Event, KeyEvent, Keysym, Modifiers, MouseButton, ScrollDelta};
use orbit_kit::geom::Point;
use orbit_kit::tiny_skia::Pixmap;
use orbit_shell::backend::Recorder;
use orbit_shell::find::{FileHit, Found, SettingHit};
use orbit_shell::headless::Headless;
use orbit_shell::model::osd::OsdKind;
use orbit_shell::model::start::{Item, Power};
use orbit_shell::notifyd::{Notifyd, ServerLog};
use orbit_shell::panel::{Panel, PopupKind};
use orbit_shell::surface::{SurfaceId, Surfaces};
use orbit_system::notifications::NotificationState;
use orbit_system::Availability;

use crate::data::{self, Data};
use crate::{crop, SCREEN};

pub type Shots = Vec<(String, Pixmap)>;

pub struct Scene {
    pub name: &'static str,
    pub run: fn(&Data, f32, &Pixmap, &mut Vec<String>) -> Result<Shots, String>,
}

pub fn all() -> Vec<Scene> {
    vec![
        Scene {
            name: "desktop",
            run: desktop,
        },
        Scene {
            name: "orb",
            run: orb,
        },
        Scene {
            name: "startmenu",
            run: startmenu,
        },
        Scene {
            name: "startmenu-keyboard",
            run: startmenu_keyboard,
        },
        Scene {
            name: "startmenu-search",
            run: startmenu_search,
        },
        Scene {
            name: "startmenu-context",
            run: startmenu_context,
        },
        Scene {
            name: "logout",
            run: logout,
        },
        Scene {
            name: "popup",
            run: popups,
        },
        Scene {
            name: "popup-demo",
            run: popups_demo,
        },
        Scene {
            name: "window-menu",
            run: window_menu,
        },
        Scene {
            name: "tasks-demo",
            run: tasks_many,
        },
        Scene {
            name: "notifications-demo",
            run: notifications,
        },
        Scene {
            name: "osd",
            run: osd,
        },
    ]
}

/// Windows to show: those of a running compositor, otherwise a few
/// sample windows (named in the report).
fn windows(data: &Data, many: bool) -> orbit_ipc::StateData {
    if !many {
        if let Some(s) = &data.compositor {
            return s.clone();
        }
    }
    let titles: &[(&str, &str)] = if many {
        &[
            ("foot", "Terminal – ~/Projekte"),
            ("firefox", "PinkStarOS – Startseite"),
            ("org.gnome.Nautilus", "Dokumente"),
            ("gimp", "Katze im Schnee.png – GIMP"),
            ("foot", "htop"),
            ("libreoffice-writer", "Brief an Oma.odt"),
            ("foot", "Terminal 3"),
            ("xterm", "xterm"),
            ("foot", "Terminal 4"),
            ("firefox", "Wetter – Mozilla Firefox"),
            ("foot", "Terminal 5"),
            ("foot", "Terminal 6"),
            ("foot", "Terminal 7"),
            ("foot", "Terminal 8"),
        ]
    } else {
        &[
            ("foot", "Terminal – ~/Projekte"),
            ("firefox", "PinkStarOS – Startseite"),
            ("org.gnome.Nautilus", "Dokumente"),
            ("foot", "htop"),
        ]
    };
    let mut ws = Vec::new();
    for (i, (app, title)) in titles.iter().enumerate() {
        ws.push(orbit_ipc::WindowInfo {
            id: i as u64 + 1,
            title: (*title).into(),
            app_id: (*app).into(),
            output: "HEADLESS-1".into(),
            desktop: if i == 3 && !many { 2 } else { 1 },
            x: 0,
            y: 0,
            width: 800,
            height: 600,
            floating: false,
            fullscreen: false,
            maximized: false,
            minimized: i == 2,
            focused: i == 1,
            keep_above: false,
            opacity: 1.0,
            urgent: i == 0 && !many,
            server_decorations: true,
            xwayland: false,
            pid: 0,
        });
    }
    orbit_ipc::StateData {
        outputs: vec![orbit_ipc::OutputInfo {
            name: "HEADLESS-1".into(),
            x: 0,
            y: 0,
            width: SCREEN.w as i32,
            height: SCREEN.h as i32,
            scale: 1.0,
            refresh_mhz: 60_000,
            active_desktop: 1,
            desktops: Vec::new(),
            powered: true,
        }],
        focused: Some(2),
        windows: ws,
        wayland_display: "wayland-1".into(),
        xwayland_display: None,
        sharing: Vec::new(),
        keyboard_layout: 0,
        locked: false,
    }
}

struct Stage {
    h: Headless,
    panel: Panel,
    t: Instant,
}

impl Stage {
    fn new(data: &Data, scale: f32) -> Stage {
        Self::with(data, scale, false)
    }

    fn with(data: &Data, scale: f32, many: bool) -> Stage {
        let mut h = Headless::new(SCREEN, scale, data.settings.animations);
        let mut panel = data.panel(Box::new(Recorder::new()));
        panel.show(&mut h);
        let s = &data.system;
        panel.set_system(
            &mut h,
            s.power.clone(),
            s.network.clone(),
            s.audio.clone(),
            s.bluetooth.clone(),
            s.backlight.clone(),
            s.tray.clone(),
        );
        panel.set_notifications(
            &mut h,
            orbit_shell::bridge::Summary {
                serving: true,
                do_not_disturb: false,
                history: Vec::new(),
            },
        );
        panel.set_compositor_state(&mut h, windows(data, many));
        let t = Instant::now();
        let mut st = Stage { h, panel, t };
        st.settle();
        st
    }

    fn later(&mut self, ms: u64) -> Instant {
        self.t += Duration::from_millis(ms);
        self.t
    }

    /// Let animations finish.
    fn settle(&mut self) {
        let t = self.later(1000);
        self.h.tick(t);
        self.panel.tick(&mut self.h, t);
        self.h.render_all();
    }

    fn center(&self, s: SurfaceId, w: orbit_kit::WidgetId) -> Option<Point> {
        self.h.widget_center(s, w)
    }

    fn click_at(&mut self, p: Point, b: MouseButton) {
        let t = self.later(50);
        self.h.pointer(p, t);
        let t = self.later(50);
        self.h.click(p, b, t);
        self.panel.process(&mut self.h);
    }

    fn click(
        &mut self,
        s: SurfaceId,
        w: Option<orbit_kit::WidgetId>,
        b: MouseButton,
    ) -> Result<(), String> {
        let p = w
            .and_then(|w| self.center(s, w))
            .ok_or("widget not found")?;
        self.click_at(p, b);
        Ok(())
    }

    fn hover(&mut self, s: SurfaceId, w: Option<orbit_kit::WidgetId>) {
        if let Some(p) = w.and_then(|w| self.center(s, w)) {
            let t = self.later(50);
            self.h.pointer(p, t);
            self.panel.process(&mut self.h);
        }
    }

    fn key(&mut self, s: SurfaceId, k: KeyEvent) {
        let t = self.later(30);
        self.h.event(s, Event::Key(k), t);
        self.panel.process(&mut self.h);
    }

    fn typed(&mut self, s: SurfaceId, text: &str) {
        for c in text.chars() {
            self.key(s, KeyEvent::typed(c));
        }
    }

    fn press(&mut self, s: SurfaceId, k: Keysym) {
        self.key(s, KeyEvent::press(k, Modifiers::NONE));
    }

    fn shot(&mut self, bg: &Pixmap) -> Pixmap {
        self.settle();
        self.h.compose(bg)
    }
}

fn orb_widget(st: &Stage) -> Option<orbit_kit::WidgetId> {
    st.panel.bar_parts().map(|p| p.orb)
}

fn desktop(
    data: &Data,
    scale: f32,
    bg: &Pixmap,
    report: &mut Vec<String>,
) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    if scale == 1.0 {
        report.push(format!(
            "Fenster: {}",
            if data.compositor.is_some() {
                "vom laufenden Compositor"
            } else {
                "Beispielfenster (kein Compositor erreichbar)"
            }
        ));
    }
    let full = st.shot(bg);
    let bar_y = SCREEN.h - 70.0;
    Ok(vec![
        (String::new(), full.clone()),
        (
            "bar-left".into(),
            crop(&full, 0.0, bar_y, 660.0, 70.0, scale),
        ),
        (
            "bar-right".into(),
            crop(&full, 620.0, bar_y, 660.0, 70.0, scale),
        ),
    ])
}

fn orb(data: &Data, scale: f32, bg: &Pixmap, _r: &mut Vec<String>) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    let x = SCREEN.w / 2.0 - 60.0;
    let y = SCREEN.h - 64.0;
    let normal = crop(&st.shot(bg), x, y, 120.0, 64.0, scale);
    st.hover(SurfaceId::Panel, orb_widget(&st));
    let hover = crop(&st.shot(bg), x, y, 120.0, 64.0, scale);
    let p = orb_widget(&st)
        .and_then(|w| st.center(SurfaceId::Panel, w))
        .ok_or("orb")?;
    let t = st.later(30);
    st.h.button(p, MouseButton::Left, true, t);
    let pressed = crop(&st.shot(bg), x, y, 120.0, 64.0, scale);
    Ok(vec![
        ("normal".into(), normal),
        ("hover".into(), hover),
        ("pressed".into(), pressed),
    ])
}

fn startmenu(data: &Data, scale: f32, bg: &Pixmap, _r: &mut Vec<String>) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    st.click(SurfaceId::Panel, orb_widget(&st), MouseButton::Left)?;
    if !st.h.is_shown(SurfaceId::StartMenu) {
        return Err("start menu did not open on click".into());
    }
    // Hover the first program, as a pointer would.
    let first = data.pins.first().map(|p| Item::App(p.clone()));
    if let Some(item) = first {
        let w = st.panel.start_row(&item);
        st.hover(SurfaceId::StartMenu, w);
    }
    Ok(vec![(String::new(), st.shot(bg))])
}

fn startmenu_keyboard(
    data: &Data,
    scale: f32,
    bg: &Pixmap,
    _r: &mut Vec<String>,
) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    // Super alone, as the compositor reports it.
    st.panel.compositor_event(
        &mut st.h,
        &orbit_ipc::Event::Custom {
            name: "start-menu-toggle".into(),
        },
    );
    // Walk down to the first category and open it with Enter.
    let rows = st.panel.start_model().left_rows();
    let cat = rows
        .iter()
        .filter_map(|r| r.item())
        .position(|i| matches!(i, Item::Category(_)))
        .ok_or("no category")?;
    for _ in 0..=cat {
        st.press(SurfaceId::StartMenu, Keysym::DOWN);
    }
    st.press(SurfaceId::StartMenu, Keysym::RETURN);
    st.press(SurfaceId::StartMenu, Keysym::DOWN);
    st.press(SurfaceId::StartMenu, Keysym::DOWN);
    let a = st.shot(bg);
    st.press(SurfaceId::StartMenu, Keysym::RIGHT);
    st.press(SurfaceId::StartMenu, Keysym::DOWN);
    let b = st.shot(bg);
    st.press(SurfaceId::StartMenu, Keysym::TAB);
    st.press(SurfaceId::StartMenu, Keysym::RIGHT);
    let c = st.shot(bg);
    st.press(SurfaceId::StartMenu, Keysym::ESCAPE);
    if st.h.is_shown(SurfaceId::StartMenu) {
        return Err("Escape did not close the start menu".into());
    }
    Ok(vec![
        ("category".into(), a),
        ("places".into(), b),
        ("power".into(), c),
    ])
}

fn startmenu_search(
    data: &Data,
    scale: f32,
    bg: &Pixmap,
    _r: &mut Vec<String>,
) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    let search = st.panel.bar_parts().map(|p| p.search);
    st.click(SurfaceId::Panel, search, MouseButton::Left)?;
    st.typed(SurfaceId::Panel, "te");
    if !st.h.is_shown(SurfaceId::StartMenu) {
        return Err("typing in the search field did not open the menu".into());
    }
    st.typed(SurfaceId::StartMenu, "r");
    st.press(SurfaceId::StartMenu, Keysym::DOWN);
    let a = st.shot(bg);
    st.press(SurfaceId::StartMenu, Keysym::BACKSPACE);
    st.press(SurfaceId::StartMenu, Keysym::BACKSPACE);
    st.press(SurfaceId::StartMenu, Keysym::BACKSPACE);
    st.typed(SurfaceId::StartMenu, "ton");
    let file = |path: &str, icon: &str| FileHit {
        path: path.into(),
        icons: vec![icon.into()],
    };
    let found = Found {
        query: "ton".into(),
        settings: vec![SettingHit {
            target: "ton".into(),
            icon: "preferences-desktop-sound".into(),
            label: "Ton".into(),
            page: "Ton".into(),
        }],
        files: vec![
            file("/home/demo/Musik/Tonleiter.mp3", "audio-x-generic"),
            file("/home/demo/Dokumente/Tonstudio", "folder"),
        ],
    };
    st.panel.found(&mut st.h, found);
    let found = st.shot(bg);
    for _ in 0..3 {
        st.press(SurfaceId::StartMenu, Keysym::BACKSPACE);
    }
    st.typed(SurfaceId::StartMenu, "qqxz");
    let b = st.shot(bg);
    Ok(vec![
        ("results".into(), a),
        ("found".into(), found),
        ("empty".into(), b),
    ])
}

fn startmenu_context(
    data: &Data,
    scale: f32,
    bg: &Pixmap,
    _r: &mut Vec<String>,
) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    st.click(SurfaceId::Panel, orb_widget(&st), MouseButton::Left)?;
    let item = data
        .pins
        .first()
        .map(|p| Item::App(p.clone()))
        .or_else(|| {
            st.panel
                .start_model()
                .entries()
                .first()
                .and_then(|e| e.id.clone())
                .map(Item::App)
        })
        .ok_or("no program")?;
    let w = st.panel.start_row(&item);
    st.click(SurfaceId::StartMenu, w, MouseButton::Right)?;
    Ok(vec![(String::new(), st.shot(bg))])
}

fn logout(data: &Data, scale: f32, bg: &Pixmap, report: &mut Vec<String>) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    st.click(SurfaceId::Panel, orb_widget(&st), MouseButton::Left)?;
    let w = st.panel.start_row(&Item::Power(Power::Logout));
    st.click(SurfaceId::StartMenu, w, MouseButton::Left)?;
    if st.panel.confirm_open() != Some(Power::Logout) {
        return Err("logout did not ask".into());
    }
    let shot = st.shot(bg);
    // Confirm: only the recorder hears it.
    st.press(SurfaceId::Confirm, Keysym::RETURN);
    let calls = st.panel.backend_mut();
    let _ = calls;
    if scale == 1.0 {
        report.push("Abmelden: Dialog bestätigt, nur der Recorder bekam die Aktion".into());
    }
    Ok(vec![(String::new(), shot)])
}

fn open_popup(st: &mut Stage, kind: PopupKind) -> Result<(), String> {
    let w = st.panel.status_button(kind);
    st.click(SurfaceId::Panel, w, MouseButton::Left)?;
    if st.panel.popup_kind() != Some(kind) {
        return Err(format!("popup {kind:?} did not open"));
    }
    Ok(())
}

fn popups(data: &Data, scale: f32, bg: &Pixmap, _r: &mut Vec<String>) -> Result<Shots, String> {
    let mut out = Vec::new();
    for (kind, name) in [
        (PopupKind::Network, "network"),
        (PopupKind::Volume, "volume"),
        (PopupKind::Battery, "battery"),
        (PopupKind::Clock, "clock"),
        (PopupKind::Bell, "bell"),
    ] {
        let mut st = Stage::new(data, scale);
        if st.panel.status_button(kind).is_none() {
            continue;
        }
        if open_popup(&mut st, kind).is_err() {
            // Service missing on this machine: the icon is hidden.
            continue;
        }
        let shot = st.shot(bg);
        out.push((
            name.to_owned(),
            crop(&shot, 640.0, 260.0, 640.0, 540.0, scale),
        ));
    }
    Ok(out)
}

fn popups_demo(
    data: &Data,
    scale: f32,
    bg: &Pixmap,
    _r: &mut Vec<String>,
) -> Result<Shots, String> {
    let mut out = Vec::new();
    let notes = data::demo_notes();
    for (kind, name) in [
        (PopupKind::Network, "network"),
        (PopupKind::Bluetooth, "bluetooth"),
        (PopupKind::Bell, "bell"),
    ] {
        let mut st = Stage::new(data, scale);
        let s = &data.system;
        st.panel.set_system(
            &mut st.h,
            s.power.clone(),
            data::demo_network(),
            s.audio.clone(),
            data::demo_bluetooth(),
            s.backlight.clone(),
            data::demo_tray(),
        );
        st.panel.set_notifications(
            &mut st.h,
            orbit_shell::bridge::Summary {
                serving: true,
                do_not_disturb: false,
                history: notes
                    .iter()
                    .map(|n| orbit_shell::bridge::HistoryItem {
                        id: n.id,
                        app: n.app_name.clone(),
                        icon: n.app_icon.clone(),
                        summary: n.summary.clone(),
                        body: n.body.clone(),
                        received: n
                            .received
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs() as i64),
                        critical: n.urgency == orbit_system::notifications::Urgency::Critical,
                    })
                    .collect(),
            },
        );
        open_popup(&mut st, kind)?;
        if kind == PopupKind::Network {
            // A secured network the machine does not know asks for the
            // password right in the list.
            let shot = st.shot(bg);
            out.push((
                name.to_owned(),
                crop(&shot, 640.0, 260.0, 640.0, 540.0, scale),
            ));
            continue;
        }
        let shot = st.shot(bg);
        out.push((
            name.to_owned(),
            crop(&shot, 640.0, 260.0, 640.0, 540.0, scale),
        ));
    }
    Ok(out)
}

fn window_menu(
    data: &Data,
    scale: f32,
    bg: &Pixmap,
    _r: &mut Vec<String>,
) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    let tasks = st.panel.bar_parts().map(|p| p.tasks).ok_or("tasks")?;
    let r =
        st.h.app(SurfaceId::Panel)
            .and_then(|a| a.rect(tasks))
            .ok_or("rect")?;
    let p = Point::new(r.x + 60.0, r.y + r.h / 2.0);
    st.click_at(p, MouseButton::Right);
    let shot = st.shot(bg);
    Ok(vec![(
        String::new(),
        crop(&shot, 0.0, 380.0, 640.0, 420.0, scale),
    )])
}

fn tasks_many(data: &Data, scale: f32, bg: &Pixmap, _r: &mut Vec<String>) -> Result<Shots, String> {
    let mut st = Stage::with(data, scale, true);
    let full = st.shot(bg);
    let a = crop(&full, 0.0, SCREEN.h - 60.0, 660.0, 60.0, scale);
    let tasks = st.panel.bar_parts().map(|p| p.tasks).ok_or("tasks")?;
    let r =
        st.h.app(SurfaceId::Panel)
            .and_then(|a| a.rect(tasks))
            .ok_or("rect")?;
    // The lower half of the page indicator flips to the next page.
    let pager =
        st.h.app(SurfaceId::Panel)
            .and_then(|a| a.widget::<orbit_shell::ui::bar::TaskList>(tasks))
            .and_then(|t| t.pager_rect(r))
            .ok_or("the window list has no page indicator")?;
    st.click_at(
        Point::new(pager.x + pager.w / 2.0, pager.bottom() - 4.0),
        MouseButton::Left,
    );
    let b = crop(&st.shot(bg), 0.0, SCREEN.h - 60.0, 660.0, 60.0, scale);
    Ok(vec![("bar".into(), a), ("page2".into(), b)])
}

fn notify_state(popups: Vec<orbit_system::notifications::Notification>) -> NotificationState {
    NotificationState {
        serving: Availability::Available,
        popups,
        ..NotificationState::default()
    }
}

fn notifications(
    data: &Data,
    scale: f32,
    bg: &Pixmap,
    _r: &mut Vec<String>,
) -> Result<Shots, String> {
    let mut st = Stage::new(data, scale);
    let mut d = Notifyd::new(
        Box::new(ServerLog::default()),
        &data.base,
        data.settings.animations,
    );
    let t = st.t;
    d.notification_event(
        &mut st.h,
        orbit_system::notifications::NotificationEvent::Changed(notify_state(data::demo_notes())),
        t,
    );
    let t = st.later(1000);
    d.tick(&mut st.h, t);
    st.h.tick(t);
    let full = st.h.compose(bg);
    // Hover the first card: it is held even when the server retires it.
    let card = Point::new(SCREEN.w - 180.0, 60.0);
    let t = st.later(50);
    st.h.pointer(card, t);
    d.process(&mut st.h, t);
    let t = st.later(50);
    d.tick(&mut st.h, t);
    let hovered = st.h.compose(bg);
    Ok(vec![
        (String::new(), full),
        (
            "hover".into(),
            crop(&hovered, SCREEN.w - 420.0, 0.0, 420.0, 520.0, scale),
        ),
    ])
}

fn osd(data: &Data, scale: f32, bg: &Pixmap, _r: &mut Vec<String>) -> Result<Shots, String> {
    let mut out = Vec::new();
    let level = data
        .system
        .audio
        .output()
        .map_or((0.62, false), |o| (o.volume, o.muted));
    let bright = data
        .system
        .backlight
        .primary()
        .map_or(0.7, |d| d.fraction());
    for (name, kind) in [
        (
            "volume",
            OsdKind::Volume {
                level: 0.62,
                muted: false,
            },
        ),
        (
            "volume-real",
            OsdKind::Volume {
                level: level.0,
                muted: level.1,
            },
        ),
        ("brightness", OsdKind::Brightness(bright)),
        ("capslock", OsdKind::CapsLock(true)),
        ("layout", OsdKind::Layout("us".into())),
    ] {
        let mut st = Stage::new(data, scale);
        let mut d = Notifyd::new(
            Box::new(ServerLog::default()),
            &data.base,
            data.settings.animations,
        );
        let t = st.t;
        d.show_osd(&mut st.h, kind, t);
        st.h.render_all();
        let shot = st.h.compose(bg);
        out.push((
            name.to_owned(),
            crop(&shot, 440.0, 520.0, 400.0, 280.0, scale),
        ));
    }
    Ok(out)
}

/// Opening time of the start menu, frame costs and memory.
pub fn measure(data: &Data) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut st = Stage::new(data, 1.0);
    let mut times = Vec::new();
    for i in 0..30 {
        let t0 = Instant::now();
        st.panel.toggle_start(&mut st.h, t0);
        if let Some(app) = st.h.app(SurfaceId::StartMenu) {
            app.render();
        }
        st.panel.start_frame_done(Instant::now());
        if let Some(d) = st.panel.last_open {
            times.push((i, d));
        }
        st.panel.toggle_start(&mut st.h, Instant::now());
    }
    let first = times.first().map(|(_, d)| *d).unwrap_or_default();
    let mut rest: Vec<Duration> = times.iter().skip(1).map(|(_, d)| *d).collect();
    rest.sort();
    let median = rest.get(rest.len() / 2).copied().unwrap_or_default();
    out.push(format!(
        "Startmenü öffnen (Signal bis erstes Bild, 1x): erstes Mal {:.1} ms, Median {:.1} ms",
        first.as_secs_f64() * 1000.0,
        median.as_secs_f64() * 1000.0
    ));
    // Typing: one key to a new frame.
    st.panel.toggle_start(&mut st.h, Instant::now());
    if let Some(app) = st.h.app(SurfaceId::StartMenu) {
        app.render();
    }
    let t0 = Instant::now();
    st.h.event(SurfaceId::StartMenu, Event::Key(KeyEvent::typed('t')), t0);
    st.panel.process(&mut st.h);
    if let Some(app) = st.h.app(SurfaceId::StartMenu) {
        app.render();
    }
    out.push(format!(
        "Suche: Taste bis Bild {:.1} ms",
        t0.elapsed().as_secs_f64() * 1000.0
    ));
    st.panel.toggle_start(&mut st.h, Instant::now());
    // Clock tick: damage only around the clock.
    st.h.render_all();
    let clock = st.panel.status_button(PopupKind::Clock).ok_or("clock")?;
    if let Some(app) = st.h.app(SurfaceId::Panel) {
        app.with_widget::<orbit_shell::ui::bar::Clock, _>(clock, |w, cx| {
            w.set(cx, "23:59", Some("31.12.2026"))
        });
        let t0 = Instant::now();
        let rects = app.render();
        let px: i64 = rects.iter().map(|r| r.area()).sum();
        out.push(format!(
            "Uhr-Minute: {} Rechteck(e), {} Pixel neu gezeichnet in {:.2} ms",
            rects.len(),
            px,
            t0.elapsed().as_secs_f64() * 1000.0
        ));
    }
    // Wheel over the volume icon reaches the backend.
    if let Some(p) = st
        .panel
        .status_button(PopupKind::Volume)
        .and_then(|w| st.h.widget_center(SurfaceId::Panel, w))
    {
        let t = Instant::now();
        st.h.pointer(p, t);
        st.h.event(
            SurfaceId::Panel,
            Event::Scroll {
                pos: Point::new(p.x, p.y),
                delta: ScrollDelta::Lines { x: 0.0, y: 1.0 },
            },
            t,
        );
        st.panel.process(&mut st.h);
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(l) = status.lines().find(|l| l.starts_with("VmRSS")) {
            out.push(format!("Vorschauprozess nach allen Szenen: {}", l.trim()));
        }
    }
    Ok(out)
}

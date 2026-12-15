// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A panel at the bottom of the screen on wlr-layer-shell: the start button
//! with the PinkStar star on the left opens the start menu, the clock sits
//! on the right.
//!
//! `cargo run --release -p pinkstar-kit --example layer_bar -- [--menu]
//! [--submenu] [--stats] [--quit-after MS]`
//!
//! `--menu` opens the start menu once the bar is up and `--submenu` also
//! its clock submenu, for screenshots on compositors without input
//! injection. `--stats` prints the time to the first frame and the memory
//! in use.

use std::cell::Cell;
use std::process::{Command, ExitCode};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pinkstar_kit::event::{Event, KeyEvent, Keysym, Modifiers};
use pinkstar_kit::geom::{IRect, Rect, Size};
use pinkstar_kit::painter::{Align, Painter};
use pinkstar_kit::theme::colors;
use pinkstar_kit::wayland::{
    self, Edges, KeyboardMode, Layer, Repeat, Runtime, SourceId, Window, WindowDesc, WindowKind,
};
use pinkstar_kit::widget::{PaintCx, Widget};
use pinkstar_kit::widgets::{Button, Menu, MenuItem};
use pinkstar_kit::{Action, ActionKind, App, Cx, Placement, WidgetId};

/// Height of the bar in logical pixels; the compositor keeps as much free.
const HEIGHT: f32 = 40.0;
/// Distance of the start button from the bar edges.
const INSET: f32 = 4.0;
/// Room left and right of the clock text inside its tray.
const TRAY_PADDING: f32 = 12.0;
const GRID: f32 = 4.0;
/// Wide enough for the entries without the menu hugging its labels.
const MENU_WIDTH: f32 = 200.0;
/// Timers fire this long after the full minute or second, so the clock
/// never shows the old value because the timer woke up a little early.
const SLACK: Duration = Duration::from_millis(10);
/// Time between the first frame and the demo actions, so start-up work is
/// over.
const SETTLE: Duration = Duration::from_millis(300);
/// Position of the clock submenu in [`start_menu`].
const CLOCK_ENTRY: usize = 3;
const WEEKDAYS: [&str; 7] = ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"];

/// What the clock shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Settings {
    seconds: bool,
    date: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            seconds: false,
            date: true,
        }
    }
}

/// A broken-down local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LocalTime {
    year: i32,
    month: u8,
    day: u8,
    /// 0 is Sunday.
    weekday: u8,
    hour: u8,
    minute: u8,
    second: u8,
}

/// Unix seconds as local time in the zone of the process.
fn local_time(secs: i64) -> Option<LocalTime> {
    let t: libc::time_t = secs;
    // SAFETY: `tm` is plain old data for which all zero bytes are valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers point to live values of the right type and
    // localtime_r, unlike localtime, writes only into the `tm` it is given.
    let res = unsafe { libc::localtime_r(&t, &mut tm) };
    if res.is_null() {
        return None;
    }
    Some(LocalTime {
        year: tm.tm_year.checked_add(1900)?,
        month: u8::try_from(tm.tm_mon + 1).ok()?,
        day: u8::try_from(tm.tm_mday).ok()?,
        weekday: u8::try_from(tm.tm_wday).ok()?,
        hour: u8::try_from(tm.tm_hour).ok()?,
        minute: u8::try_from(tm.tm_min).ok()?,
        second: u8::try_from(tm.tm_sec).ok()?,
    })
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn format_time(t: &LocalTime, seconds: bool) -> String {
    if seconds {
        format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second)
    } else {
        format!("{:02}:{:02}", t.hour, t.minute)
    }
}

/// The date as German panels show it: `Mi., 15.01.2025`.
fn format_date(t: &LocalTime) -> String {
    let day = WEEKDAYS.get(usize::from(t.weekday)).copied().unwrap_or("");
    format!("{day}., {:02}.{:02}.{}", t.day, t.month, t.year)
}

/// Time from `now` (since the epoch) until just after the next full minute,
/// or the next full second when the clock shows seconds. Zones are whole
/// minutes off UTC, so the boundaries are the same in local time.
fn until_next(now: Duration, seconds: bool) -> Duration {
    let period: u128 = if seconds {
        1_000_000_000
    } else {
        60_000_000_000
    };
    let left = period - now.as_nanos() % period;
    Duration::from_nanos(u64::try_from(left).unwrap_or(0)) + SLACK
}

/// `text` with every digit replaced by `widest`, so the clock is measured
/// for the widest time it can show and does not change size every minute.
fn widest_template(text: &str, widest: char) -> String {
    text.chars()
        .map(|c| if c.is_ascii_digit() { widest } else { c })
        .collect()
}

fn grid_up(v: f32) -> f32 {
    (v / GRID).ceil() * GRID
}

/// Commands of the start menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuChoice {
    Terminal,
    Home,
    Seconds,
    Date,
    Quit,
}

impl MenuChoice {
    fn parse(command: &str) -> Option<Self> {
        Some(match command {
            "terminal" => Self::Terminal,
            "home" => Self::Home,
            "seconds" => Self::Seconds,
            "date" => Self::Date,
            "quit" => Self::Quit,
            _ => return None,
        })
    }
}

fn start_menu(s: Settings) -> Vec<MenuItem> {
    vec![
        MenuItem::action("&Terminal", "terminal").icon("utilities-terminal"),
        MenuItem::action("&Persönlicher Ordner", "home").icon("folder-home"),
        MenuItem::separator(),
        MenuItem::submenu(
            "&Uhr",
            vec![
                MenuItem::check("&Sekunden anzeigen", "seconds", s.seconds),
                MenuItem::check("&Datum anzeigen", "date", s.date),
            ],
        )
        .icon("preferences-system-time"),
        MenuItem::separator(),
        MenuItem::action("Leiste &beenden", "quit").icon("application-exit"),
    ]
}

/// The terminal to start: `$TERMINAL`, otherwise foot.
fn terminal(env: Option<String>) -> String {
    env.filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "foot".to_owned())
}

/// Root of the bar, dark like the active title bars: graphite to ink with a
/// sheen on the upper half, an ink contour and a gloss line along the top.
/// Lays out the start button on the left and the clock on the right.
struct Bar;

impl Widget for Bar {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(if avail.w.is_finite() { avail.w } else { 0.0 }, HEIGHT)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let children = cx.children();
        let [start, clock] = children.as_slice() else {
            return;
        };
        let s = cx.measure(*start, Size::new(f32::INFINITY, rect.h));
        let start_rect = Rect::new(rect.x + INSET, rect.y + INSET, s.w, rect.h - 2.0 * INSET);
        cx.place(*start, start_rect);
        let c = cx.measure(*clock, Size::new(f32::INFINITY, rect.h));
        cx.place(*clock, Rect::new(rect.right() - c.w, rect.y, c.w, rect.h));
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let d = p.dev(cx.rect);
        let h = p.hair();
        p.fill_dev_gradient(
            d,
            &[
                (0.0, colors::GRAPHITE_TOP),
                (0.5, colors::GRAPHITE_MID),
                (1.0, colors::INK),
            ],
        );
        p.fill_dev_gradient(
            IRect::new(d.x, d.y, d.w, d.h / 2),
            &[
                (0.0, colors::WHITE.with_alpha(20)),
                (1.0, colors::WHITE.with_alpha(0)),
            ],
        );
        p.fill_dev(IRect::new(d.x, d.y, d.w, h), colors::INK);
        p.fill_dev(
            IRect::new(d.x, d.y + h, d.w, h),
            colors::WHITE.with_alpha(72),
        );
    }
}

/// Time and date in a tray sunk into the bar.
struct Clock {
    time: String,
    date: Option<String>,
}

impl Clock {
    fn set(&mut self, cx: &mut Cx<'_>, time: String, date: Option<String>) {
        if time == self.time && date == self.date {
            return;
        }
        let resize = time.len() != self.time.len() || date != self.date;
        self.time = time;
        self.date = date;
        if resize {
            cx.request_layout();
        }
        cx.request_paint();
    }
}

impl Widget for Clock {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let fonts = cx.theme().fonts.clone();
        let mut widest = ('0', 0.0);
        for c in '0'..='9' {
            let w = cx.text_width(c.encode_utf8(&mut [0; 4]), fonts.ui_bold);
            if w > widest.1 {
                widest = (c, w);
            }
        }
        let time = cx.text_width(&widest_template(&self.time, widest.0), fonts.ui_bold);
        let date = self
            .date
            .as_deref()
            .map_or(0.0, |d| cx.text_width(d, fonts.small));
        Size::new(grid_up(time.max(date).ceil() + 2.0 * TRAY_PADDING), HEIGHT)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (time_font, date_font) = (theme.fonts.ui_bold, theme.fonts.small);
        let r = cx.rect;
        let d = p.dev(r);
        let h = p.hair();
        // Below the contour and the gloss line of the bar, darker than the
        // bar and with an etched edge, so the tray looks pressed into it.
        let body = IRect::new(d.x, d.y + 2 * h, d.w, d.h - 2 * h);
        p.fill_dev(body, colors::INK.with_alpha(96));
        p.fill_dev(IRect::new(d.x, body.y, h, body.h), colors::INK);
        p.fill_dev(
            IRect::new(d.x + h, body.y, h, body.h),
            colors::GRAPHITE_LIGHT.with_alpha(144),
        );
        let shadow = Some(colors::INK);
        let text = Rect::new(r.x + 2.0, r.y, r.w - 2.0, r.h);
        match &self.date {
            Some(date) => {
                let top = Rect::new(text.x, r.y + 4.0, text.w, 18.0);
                let bottom = Rect::new(text.x, r.y + 20.0, text.w, 16.0);
                p.text_shadowed(
                    top,
                    &self.time,
                    time_font,
                    colors::WHITE,
                    shadow,
                    Align::Center,
                );
                p.text_shadowed(
                    bottom,
                    date,
                    date_font,
                    colors::LIGHT_GRAY,
                    shadow,
                    Align::Center,
                );
            }
            None => {
                let line = Rect::new(text.x, r.y + 2.0, text.w, r.h - 2.0);
                p.text_shadowed(
                    line,
                    &self.time,
                    time_font,
                    colors::WHITE,
                    shadow,
                    Align::Center,
                );
            }
        }
    }
}

/// State shared by the action handler and the clock timer.
struct Shared {
    window: Window,
    start: WidgetId,
    clock: WidgetId,
    settings: Cell<Settings>,
    timer: Cell<Option<SourceId>>,
}

fn update_clock(rt: &mut Runtime, s: &Shared) {
    let Some(t) = i64::try_from(since_epoch().as_secs())
        .ok()
        .and_then(local_time)
    else {
        return;
    };
    let settings = s.settings.get();
    let time = format_time(&t, settings.seconds);
    let date = settings.date.then(|| format_date(&t));
    if let Some(app) = rt.ui(s.window) {
        app.with_widget::<Clock, _>(s.clock, |c, cx| c.set(cx, time, date));
    }
}

/// (Re)start the clock timer for the current settings; it wakes the
/// process once a minute, or once a second with seconds shown.
fn schedule(rt: &mut Runtime, s: &Rc<Shared>) {
    if let Some(old) = s.timer.take() {
        rt.remove_source(old);
    }
    let first = until_next(since_epoch(), s.settings.get().seconds);
    let shared = Rc::clone(s);
    let id = rt.add_timer(first, move |rt| {
        update_clock(rt, &shared);
        Repeat::After(until_next(since_epoch(), shared.settings.get().seconds))
    });
    match id {
        Ok(id) => s.timer.set(Some(id)),
        Err(e) => eprintln!("layer_bar: Uhr läuft nicht: {e}"),
    }
}

fn open_menu(app: &mut App, s: &Shared, highlight: Option<usize>) {
    let Some(button) = app.rect(s.start) else {
        return;
    };
    let mut menu = Menu::new(start_menu(s.settings.get())).min_width(MENU_WIDTH);
    if let Some(i) = highlight {
        menu = menu.highlight(i);
    }
    // Anchored to the full height of the bar, the menu sits on its top
    // edge instead of reaching into it. There is no room below a bottom
    // bar; the kit knows the output area and opens the menu above.
    let anchor = Rect::new(button.x, 0.0, button.w, app.size().h);
    app.open_popup(menu, Placement::Below(anchor));
}

/// Start a program and reap it on a worker thread once it exits.
fn launch(rt: &mut Runtime, program: &str, args: &[&str]) {
    let child = match Command::new(program).args(args).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("layer_bar: {program} startet nicht: {e}");
            return;
        }
    };
    let mut child = child;
    if let Err(e) = rt.spawn(move || child.wait(), |_, _| {}) {
        eprintln!("layer_bar: {e}");
    }
}

fn on_action(rt: &mut Runtime, s: &Rc<Shared>, action: Action) {
    match action.kind {
        ActionKind::Clicked if action.source == s.start => {
            if let Some(app) = rt.ui(s.window) {
                open_menu(app, s, None);
            }
        }
        ActionKind::Menu(command) => match MenuChoice::parse(&command) {
            Some(MenuChoice::Terminal) => {
                launch(rt, &terminal(std::env::var("TERMINAL").ok()), &[]);
            }
            Some(MenuChoice::Home) => {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/".to_owned());
                launch(rt, "xdg-open", &[&home]);
            }
            Some(MenuChoice::Seconds) => {
                let mut settings = s.settings.get();
                settings.seconds = !settings.seconds;
                s.settings.set(settings);
                update_clock(rt, s);
                schedule(rt, s);
            }
            Some(MenuChoice::Date) => {
                let mut settings = s.settings.get();
                settings.date = !settings.date;
                s.settings.set(settings);
                update_clock(rt, s);
            }
            Some(MenuChoice::Quit) => rt.quit(),
            None => {}
        },
        _ => {}
    }
}

struct Options {
    menu: bool,
    submenu: bool,
    stats: bool,
    quit_after: Option<Duration>,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        menu: false,
        submenu: false,
        stats: false,
        quit_after: None,
    };
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--menu" => o.menu = true,
            "--submenu" => {
                o.menu = true;
                o.submenu = true;
            }
            "--stats" => o.stats = true,
            "--quit-after" => {
                let v = args.next().ok_or("--quit-after braucht Millisekunden")?;
                let ms = v.parse().map_err(|_| format!("ungültige Dauer: {v}"))?;
                o.quit_after = Some(Duration::from_millis(ms));
            }
            s => return Err(format!("unbekannte Option {s}")),
        }
    }
    Ok(o)
}

/// Resident memory of this process in KiB.
fn rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn report(rt: &Runtime, w: Window) {
    let Some(s) = rt.stats(w) else {
        return;
    };
    let first = s.first_commit.map_or_else(
        || "-".to_owned(),
        |d| format!("{:.1} ms", d.as_secs_f64() * 1e3),
    );
    let rss = rss_kib().map_or_else(
        || "-".to_owned(),
        |k| format!("{:.1} MiB", k as f64 / 1024.0),
    );
    println!(
        "Leiste: erstes Bild {first}, Speicher {rss}, Bilder {}, kopiert {} B",
        s.frames, s.damage_bytes
    );
}

/// Once the first frame is out: print the numbers and open the menus the
/// options ask for.
fn after_start(rt: &mut Runtime, s: &Rc<Shared>, o: &Options) {
    if o.stats {
        report(rt, s.window);
    }
    if !o.menu {
        return;
    }
    let highlight = o.submenu.then_some(CLOCK_ENTRY);
    if let Some(app) = rt.ui(s.window) {
        open_menu(app, s, highlight);
    }
    if o.submenu {
        let right = KeyEvent::press(Keysym::RIGHT, Modifiers::default());
        rt.inject(s.window, Event::Key(right));
    }
}

fn setup(rt: &mut Runtime, o: Options) -> Result<(), wayland::Error> {
    let anchor = Edges {
        top: false,
        bottom: true,
        left: true,
        right: true,
    };
    let mut desc = WindowDesc::layer("pinkstar-bar", Size::new(0.0, HEIGHT), Layer::Top, anchor);
    if let WindowKind::Layer(l) = &mut desc.kind {
        l.exclusive_zone = HEIGHT as i32;
        // Clicking the bar gives it the keyboard, so the start menu can be
        // used with the arrow keys; otherwise windows keep it.
        l.keyboard = KeyboardMode::OnDemand;
    }
    let mut ids = None;
    let window = rt.open_window(desc, |app| {
        let root = app.add(Bar);
        let start = app.add_child(root, Button::new("Start").icon("pinkstar"));
        let clock = app.add_child(
            root,
            Clock {
                time: String::new(),
                date: None,
            },
        );
        app.set_root(root);
        ids = Some((start, clock));
    })?;
    let Some((start, clock)) = ids else {
        return Ok(());
    };
    let shared = Rc::new(Shared {
        window,
        start,
        clock,
        settings: Cell::new(Settings::default()),
        timer: Cell::new(None),
    });
    update_clock(rt, &shared);
    schedule(rt, &shared);
    let s = Rc::clone(&shared);
    rt.on_action(window, move |rt, action| on_action(rt, &s, action));
    let quit_after = o.quit_after;
    if o.stats || o.menu {
        let s = Rc::clone(&shared);
        rt.add_timer(SETTLE, move |rt| {
            if rt.stats(s.window).and_then(|st| st.first_commit).is_none() {
                return Repeat::After(SETTLE);
            }
            after_start(rt, &s, &o);
            Repeat::Stop
        })?;
    }
    if let Some(after) = quit_after {
        rt.add_timer(after, |rt| {
            rt.quit();
            Repeat::Stop
        })?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("layer_bar: {e}");
            return ExitCode::FAILURE;
        }
    };
    match wayland::run(|rt| setup(rt, options)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("layer_bar: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u8, minute: u8, second: u8) -> LocalTime {
        LocalTime {
            year: 2025,
            month: 1,
            day: 15,
            weekday: 3,
            hour,
            minute,
            second,
        }
    }

    #[test]
    fn formats_time_with_leading_zeros() {
        assert_eq!(format_time(&at(9, 5, 7), false), "09:05");
        assert_eq!(format_time(&at(9, 5, 7), true), "09:05:07");
        assert_eq!(format_time(&at(23, 59, 60), true), "23:59:60");
    }

    #[test]
    fn formats_german_dates() {
        assert_eq!(format_date(&at(0, 0, 0)), "Mi., 15.01.2025");
        let sunday = LocalTime {
            weekday: 0,
            day: 2,
            month: 11,
            ..at(0, 0, 0)
        };
        assert_eq!(format_date(&sunday), "So., 02.11.2025");
    }

    #[test]
    fn wakes_up_just_after_the_next_boundary() {
        let now = Duration::from_millis(1_736_950_000_250);
        // 1736950000 s is 40 s past a full minute.
        assert_eq!(
            until_next(now, false),
            Duration::from_millis(19_750) + SLACK
        );
        assert_eq!(until_next(now, true), Duration::from_millis(750) + SLACK);
        let exact = Duration::from_secs(1_736_949_960);
        assert_eq!(until_next(exact, false), Duration::from_secs(60) + SLACK);
        let nanos = Duration::new(1_736_949_960, 1);
        assert_eq!(
            until_next(nanos, true),
            Duration::from_nanos(999_999_999) + SLACK
        );
    }

    #[test]
    fn measures_the_widest_digits() {
        assert_eq!(widest_template("09:05", '8'), "88:88");
        assert_eq!(widest_template("Mi., 15.01.", '0'), "Mi., 00.00.");
    }

    #[test]
    fn rounds_up_to_the_grid() {
        assert_eq!(grid_up(81.0), 84.0);
        assert_eq!(grid_up(84.0), 84.0);
        assert_eq!(grid_up(0.5), 4.0);
    }

    #[test]
    fn epoch_is_a_plausible_local_time() {
        let t = local_time(0).unwrap_or_else(|| panic!("localtime_r failed"));
        // Depending on the zone the epoch falls on the last day of 1969.
        assert!(matches!((t.year, t.month), (1970, 1) | (1969, 12)));
        assert!(t.weekday == 4 || t.weekday == 3);
        assert!(t.hour < 24 && t.minute < 60);
    }

    #[test]
    fn menu_commands_round_trip() {
        let items = start_menu(Settings::default());
        assert_eq!(items[CLOCK_ENTRY].label(), "Uhr");
        let commands: Vec<&str> = items
            .iter()
            .map(MenuItem::command)
            .filter(|c| !c.is_empty())
            .collect();
        assert_eq!(commands, ["terminal", "home", "quit"]);
        for c in ["terminal", "home", "seconds", "date", "quit"] {
            assert!(MenuChoice::parse(c).is_some(), "{c}");
        }
        assert_eq!(MenuChoice::parse("format"), None);
    }

    #[test]
    fn picks_the_terminal() {
        assert_eq!(terminal(None), "foot");
        assert_eq!(terminal(Some(" ".to_owned())), "foot");
        assert_eq!(terminal(Some("alacritty".to_owned())), "alacritty");
    }

    #[test]
    fn reads_options() {
        let args = |v: &[&str]| {
            v.iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>()
                .into_iter()
        };
        let o = parse(args(&[])).unwrap_or_else(|e| panic!("{e}"));
        assert!(!o.menu && !o.submenu && !o.stats && o.quit_after.is_none());
        let o = parse(args(&["--submenu", "--stats", "--quit-after", "1500"]))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(o.menu && o.submenu && o.stats);
        assert_eq!(o.quit_after, Some(Duration::from_millis(1500)));
        assert!(parse(args(&["--quit-after"])).is_err());
        assert!(parse(args(&["--laut"])).is_err());
    }
}

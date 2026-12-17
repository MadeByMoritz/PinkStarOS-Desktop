// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The window list and the desktop switcher of the panel.
//!
//! The model mirrors the compositor: a `state` snapshot at start, then the
//! IPC events. Every user gesture becomes an action string of
//! `orbit-ipc`, so the widgets never talk to the compositor themselves.

use orbit_i18n::tr;
use orbit_ipc::{Action, Event, OutputInfo, StateData, WindowInfo};

/// Most desktops there can be, and the number of them unless the settings
/// say otherwise.
pub const DESKTOPS: u8 = 9;

/// One cell of the desktop switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopCell {
    /// 1 to 9.
    pub index: u8,
    pub active: bool,
    pub occupied: bool,
    pub urgent: bool,
}

/// One entry of the window list.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub app_id: String,
    pub active: bool,
    pub minimized: bool,
    pub urgent: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TaskModel {
    /// Desktops there are.
    count: u8,
    /// Output the panel sits on; `None` follows the first output.
    output: Option<String>,
    outputs: Vec<OutputInfo>,
    /// In opening order, which is the order of the window list.
    windows: Vec<WindowInfo>,
    focused: Option<u64>,
    /// Windows minimized by "show desktop", restored by the next click.
    shown_desktop: Vec<u64>,
}

impl TaskModel {
    pub fn new(output: Option<String>) -> Self {
        Self {
            output,
            count: DESKTOPS,
            ..Self::default()
        }
    }

    pub fn set_count(&mut self, count: u8) {
        self.count = count.clamp(1, DESKTOPS);
    }

    /// Replace everything with a state snapshot.
    pub fn set_state(&mut self, state: StateData) {
        self.outputs = state.outputs;
        let mut windows = state.windows;
        windows.sort_by_key(|w| w.id);
        self.windows = windows;
        self.focused = state.focused;
        self.shown_desktop.clear();
    }

    fn output_name(&self) -> Option<&str> {
        match &self.output {
            Some(o) => Some(o.as_str()),
            None => self.outputs.first().map(|o| o.name.as_str()),
        }
    }

    fn on_output(&self, w: &WindowInfo) -> bool {
        self.output_name().is_none_or(|o| w.output == o)
    }

    /// Apply one compositor event; returns whether the panel has to be
    /// updated.
    pub fn apply(&mut self, event: &Event) -> bool {
        match event {
            Event::Focus { window } => {
                let changed = self.focused != *window;
                self.focused = *window;
                for w in &mut self.windows {
                    w.focused = Some(w.id) == *window;
                }
                changed
            }
            Event::Desktop { output, desktop } => {
                let mut changed = false;
                for o in &mut self.outputs {
                    if &o.name == output && o.active_desktop != *desktop {
                        o.active_desktop = *desktop;
                        changed = true;
                    }
                }
                if changed {
                    self.shown_desktop.clear();
                }
                changed
            }
            Event::WindowOpened { info, .. } | Event::WindowChanged { info, .. } => {
                if let Some(w) = self.windows.iter_mut().find(|w| w.id == info.id) {
                    if w == info {
                        return false;
                    }
                    *w = info.clone();
                } else {
                    self.windows.push(info.clone());
                }
                if info.focused {
                    self.focused = Some(info.id);
                }
                true
            }
            Event::WindowClosed { window } => {
                let before = self.windows.len();
                self.windows.retain(|w| w.id != *window);
                self.shown_desktop.retain(|id| id != window);
                if self.focused == Some(*window) {
                    self.focused = None;
                }
                before != self.windows.len()
            }
            Event::OutputAdded { .. } | Event::OutputRemoved { .. } => true,
            // Everything else (tiling, locking, screenshots, ...) leaves the
            // window list as it is.
            _ => false,
        }
    }

    pub fn active_desktop(&self) -> u8 {
        let name = self.output_name();
        self.outputs
            .iter()
            .find(|o| Some(o.name.as_str()) == name)
            .map_or(1, |o| o.active_desktop)
    }

    pub fn desktops(&self) -> Vec<DesktopCell> {
        let active = self.active_desktop();
        (1..=self.count)
            .map(|index| {
                let mut on = self
                    .windows
                    .iter()
                    .filter(|w| w.desktop == index && self.on_output(w));
                let occupied = on.clone().next().is_some();
                DesktopCell {
                    index,
                    active: index == active,
                    occupied,
                    urgent: on.any(|w| w.urgent),
                }
            })
            .collect()
    }

    /// Windows of the active desktop in list order.
    pub fn tasks(&self) -> Vec<Task> {
        let desktop = self.active_desktop();
        self.windows
            .iter()
            .filter(|w| w.desktop == desktop && self.on_output(w))
            .map(|w| Task {
                id: w.id,
                title: if w.title.trim().is_empty() {
                    w.app_id.clone()
                } else {
                    w.title.clone()
                },
                app_id: w.app_id.clone(),
                active: self.focused == Some(w.id) && !w.minimized,
                minimized: w.minimized,
                urgent: w.urgent,
            })
            .collect()
    }

    /// Every window, on whatever desktop.
    pub fn all(&self) -> &[WindowInfo] {
        &self.windows
    }

    pub fn window(&self, id: u64) -> Option<&WindowInfo> {
        self.windows.iter().find(|w| w.id == id)
    }

    /// Left click on an entry: the active window minimizes, any other
    /// one comes to the front.
    pub fn click(&self, id: u64) -> Option<String> {
        let w = self.window(id)?;
        let inner = if self.focused == Some(id) && !w.minimized {
            Action::Minimize
        } else {
            Action::Activate
        };
        Some(Action::Window(id, Box::new(inner)).to_string())
    }

    /// Middle click: close.
    pub fn middle_click(&self, id: u64) -> Option<String> {
        self.window(id)?;
        Some(Action::Window(id, Box::new(Action::Close)).to_string())
    }

    pub fn switch_to(&self, desktop: u8) -> Option<String> {
        ((1..=self.count).contains(&desktop) && desktop != self.active_desktop())
            .then(|| Action::Desktop(desktop).to_string())
    }

    /// Mouse wheel over the switcher: one desktop per notch, no wrap.
    pub fn scroll(&self, down: bool) -> Option<String> {
        let a = self.active_desktop();
        let next = if down {
            a.saturating_add(1)
        } else {
            a.saturating_sub(1)
        };
        self.switch_to(next)
    }

    /// The thin "show desktop" strip: minimize everything on the active
    /// desktop, a second click restores exactly those windows.
    pub fn toggle_show_desktop(&mut self) -> Vec<String> {
        if !self.shown_desktop.is_empty() {
            let ids = std::mem::take(&mut self.shown_desktop);
            return ids
                .into_iter()
                .filter(|id| self.window(*id).is_some_and(|w| w.minimized))
                .map(|id| Action::Window(id, Box::new(Action::Activate)).to_string())
                .collect();
        }
        let ids: Vec<u64> = self
            .tasks()
            .iter()
            .filter(|t| !t.minimized)
            .map(|t| t.id)
            .collect();
        let actions = ids
            .iter()
            .map(|&id| Action::Window(id, Box::new(Action::Minimize)).to_string())
            .collect();
        self.shown_desktop = ids;
        actions
    }

    /// The window menu of an entry, as (label, command, checked) rows;
    /// commands are the IPC action strings. `None` checked means a plain
    /// entry, an empty command a separator.
    pub fn window_menu(&self, id: u64) -> Vec<MenuRow> {
        let Some(w) = self.window(id) else {
            return Vec::new();
        };
        let act = |a: Action| Action::Window(id, Box::new(a)).to_string();
        let mut rows = Vec::new();
        let desktops = (1..=self.count)
            .map(|d| MenuRow {
                label: tr!("Desktop {d}", d = d),
                command: act(Action::MoveToDesktop(d)),
                checked: Some(w.desktop == d),
                enabled: w.desktop != d,
                children: Vec::new(),
            })
            .collect();
        rows.push(MenuRow {
            label: tr("Auf Desktop verschieben").into(),
            command: String::new(),
            checked: None,
            enabled: true,
            children: desktops,
        });
        rows.push(MenuRow::check(
            tr("Schwebend"),
            act(Action::ToggleFloating),
            w.floating,
        ));
        rows.push(MenuRow::check(
            tr("Immer im Vordergrund"),
            act(Action::KeepAbove),
            w.keep_above,
        ));
        rows.push(MenuRow::separator());
        if w.minimized {
            rows.push(MenuRow::plain(
                tr("Wiederherstellen"),
                act(Action::Activate),
            ));
        } else {
            rows.push(MenuRow::plain(tr("Minimieren"), act(Action::Minimize)));
        }
        rows.push(MenuRow::plain(
            if w.maximized {
                tr("Maximierung aufheben")
            } else {
                tr("Maximieren")
            },
            act(Action::Maximize),
        ));
        rows.push(MenuRow::separator());
        rows.push(MenuRow::plain(tr("Schließen"), act(Action::Close)));
        rows
    }
}

/// A menu entry independent of the widget kit.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuRow {
    pub label: String,
    pub command: String,
    pub checked: Option<bool>,
    pub enabled: bool,
    pub children: Vec<MenuRow>,
}

impl MenuRow {
    pub fn plain(label: &str, command: String) -> Self {
        Self {
            label: label.into(),
            command,
            checked: None,
            enabled: true,
            children: Vec::new(),
        }
    }

    pub fn check(label: &str, command: String, checked: bool) -> Self {
        Self {
            checked: Some(checked),
            ..Self::plain(label, command)
        }
    }

    pub fn separator() -> Self {
        Self::plain("", String::new())
    }

    pub fn is_separator(&self) -> bool {
        self.label.is_empty()
    }
}

/// How the window list spreads its entries over pages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TaskPages {
    /// Entries on one page.
    pub per_page: usize,
    /// Width of every entry.
    pub width: f32,
    /// Number of pages; more than one shows the page indicator.
    pub pages: usize,
}

/// Entry widths: as wide as `max` while there is room, then shrinking
/// evenly down to `min`. When even that does not fit, the entries are split
/// into pages the mouse wheel flips through, and `indicator` is kept free
/// at the end for the page indicator. `gap` separates entries.
pub fn page_tasks(
    count: usize,
    avail: f32,
    max: f32,
    min: f32,
    indicator: f32,
    gap: f32,
) -> TaskPages {
    if count == 0 || avail <= 0.0 {
        return TaskPages {
            per_page: 0,
            width: 0.0,
            pages: 0,
        };
    }
    let n = count as f32;
    let even = ((avail - gap * (n - 1.0)) / n).floor();
    if even >= min {
        return TaskPages {
            per_page: count,
            width: even.min(max),
            pages: 1,
        };
    }
    let room = avail - indicator - gap;
    let per_page = (((room + gap) / (min + gap)).floor() as usize).max(1);
    let k = per_page as f32;
    let width = ((room - gap * (k - 1.0)) / k).floor().clamp(0.0, max);
    TaskPages {
        per_page,
        width,
        pages: count.div_ceil(per_page),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: u64, desktop: u8, title: &str) -> WindowInfo {
        WindowInfo {
            id,
            title: title.into(),
            app_id: "foot".into(),
            output: "HDMI-1".into(),
            desktop,
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            floating: false,
            fullscreen: false,
            maximized: false,
            minimized: false,
            focused: false,
            keep_above: false,
            opacity: 1.0,
            urgent: false,
            server_decorations: true,
            xwayland: false,
            pid: 0,
        }
    }

    fn output(active: u8) -> OutputInfo {
        OutputInfo {
            name: "HDMI-1".into(),
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
            scale: 1.0,
            refresh_mhz: 60_000,
            active_desktop: active,
            desktops: Vec::new(),
            powered: true,
        }
    }

    fn model() -> TaskModel {
        let mut m = TaskModel::new(None);
        m.set_state(StateData {
            outputs: vec![output(1)],
            windows: vec![win(2, 1, "Zwei"), win(1, 1, "Eins"), win(3, 3, "Drei")],
            focused: Some(2),
            wayland_display: "wayland-1".into(),
            xwayland_display: None,
            sharing: Vec::new(),
            keyboard_layout: 0,
            locked: false,
        });
        m
    }

    #[test]
    fn lists_windows_of_the_active_desktop_in_order() {
        let m = model();
        let t = m.tasks();
        assert_eq!(t.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2]);
        assert!(t[1].active && !t[0].active);
        let d = m.desktops();
        assert_eq!(d.len(), 9);
        assert!(d[0].active && d[0].occupied);
        assert!(!d[1].occupied && d[2].occupied && !d[2].active);
    }

    #[test]
    fn click_minimizes_the_active_and_activates_others() {
        let m = model();
        assert_eq!(m.click(2).as_deref(), Some("window 2 minimize"));
        assert_eq!(m.click(1).as_deref(), Some("window 1 activate"));
        assert_eq!(m.middle_click(1).as_deref(), Some("window 1 close"));
        assert_eq!(m.click(99), None);
    }

    #[test]
    fn events_update_the_model() {
        let mut m = model();
        assert!(m.apply(&Event::Desktop {
            output: "HDMI-1".into(),
            desktop: 3
        }));
        assert_eq!(m.tasks().len(), 1);
        let mut w = win(4, 3, "Vier");
        w.urgent = true;
        assert!(m.apply(&Event::WindowOpened {
            window: 4,
            info: w.clone()
        }));
        assert!(!m.apply(&Event::WindowChanged { window: 4, info: w }));
        assert!(m.desktops()[2].urgent);
        assert!(m.apply(&Event::WindowClosed { window: 3 }));
        assert!(!m.apply(&Event::WindowClosed { window: 3 }));
        assert_eq!(m.tasks().len(), 1);
        assert!(m.apply(&Event::Focus { window: Some(4) }));
        assert!(m.tasks()[0].active);
    }

    #[test]
    fn switching_and_scrolling_stay_in_range() {
        let m = model();
        assert_eq!(m.switch_to(1), None);
        assert_eq!(m.switch_to(4).as_deref(), Some("desktop 4"));
        assert_eq!(m.switch_to(10), None);
        assert_eq!(m.scroll(true).as_deref(), Some("desktop 2"));
        assert_eq!(m.scroll(false), None);
    }

    #[test]
    fn show_desktop_restores_what_it_hid() {
        let mut m = model();
        let hide = m.toggle_show_desktop();
        assert_eq!(hide, ["window 1 minimize", "window 2 minimize"]);
        for id in [1, 2] {
            let mut w = m.window(id).cloned().unwrap_or_else(|| win(id, 1, ""));
            w.minimized = true;
            m.apply(&Event::WindowChanged {
                window: id,
                info: w,
            });
        }
        assert_eq!(
            m.toggle_show_desktop(),
            ["window 1 activate", "window 2 activate"]
        );
    }

    #[test]
    fn window_menu_marks_the_current_state() {
        let m = model();
        let rows = m.window_menu(3);
        assert_eq!(rows[0].children.len(), 9);
        assert!(!rows[0].children[2].enabled);
        assert_eq!(rows[0].children[0].command, "window 3 move-to-desktop 1");
        assert_eq!(rows[1].command, "window 3 toggle-floating");
        assert!(rows.iter().any(|r| r.is_separator()));
        assert_eq!(
            rows.last().map(|r| r.command.as_str()),
            Some("window 3 close")
        );
        assert!(m.window_menu(42).is_empty());
    }

    #[test]
    fn tasks_shrink_then_split_into_pages() {
        let f = page_tasks(2, 600.0, 200.0, 96.0, 24.0, 4.0);
        assert_eq!((f.per_page, f.width, f.pages), (2, 200.0, 1));
        let f = page_tasks(4, 420.0, 200.0, 96.0, 24.0, 4.0);
        assert_eq!((f.per_page, f.width, f.pages), (4, 102.0, 1));
        // Eight entries do not fit at 96 px: three per page plus indicator.
        let f = page_tasks(8, 400.0, 200.0, 96.0, 24.0, 4.0);
        assert_eq!((f.per_page, f.pages), (3, 3));
        assert!(f.width >= 96.0);
        assert!(3.0 * f.width + 2.0 * 4.0 + 4.0 + 24.0 <= 400.0);
        // Even a tiny bar shows one entry per page.
        let f = page_tasks(5, 60.0, 200.0, 96.0, 24.0, 4.0);
        assert_eq!((f.per_page, f.pages), (1, 5));
        assert_eq!(page_tasks(0, 100.0, 200.0, 96.0, 24.0, 4.0).pages, 0);
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Menus: popup menus with submenus, check and radio entries, and the menu
//! bar that opens them.
//!
//! A chosen entry goes to the widget that opened the menu as a
//! [`MenuCommand`] message; menus the application opened itself report an
//! [`ActionKind::Menu`] action instead.

use std::time::{Duration, Instant};

use orbit_i18n::tr;

use crate::app::{Cx, Placement};
use crate::event::{KeyEvent, Keysym, MouseButton};
use crate::geom::{IRect, Point, Rect, Size};
use crate::painter::{Align, Direction, Fill, Painter};
use crate::speech::{join, on_off, Speech};
use crate::text::Mnemonic;
use crate::theme::{Metrics, PlasticKind, VisualState};
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent, WidgetId};
use crate::widgets::tooltip::grid_up;

/// Room between the frame of a menu and its entries.
const PAD: f32 = 4.0;
/// Height of a separator line.
const SEPARATOR: f32 = 8.0;
/// Icon or check column left of the labels.
const GUTTER: f32 = 28.0;
/// Column right of the shortcuts for the submenu arrow.
const ARROW: f32 = 24.0;
/// Least room between a label and its shortcut.
const SHORTCUT_GAP: f32 = 32.0;
/// How long the pointer rests on an entry before its submenu opens or
/// another submenu closes, so diagonal moves towards a submenu work.
const SUBMENU_DELAY: Duration = Duration::from_millis(250);

/// A chosen menu entry, sent to the widget that opened the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuCommand(pub String);

/// Sent by a menu to its owner when Left or Right leaves it sideways; menu
/// bars open the neighbouring menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuNeighbour(pub i32);

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Action,
    Check(bool),
    Radio(bool),
    Submenu(Vec<MenuItem>),
    Separator,
}

/// One entry of a menu.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    label: Mnemonic,
    command: String,
    shortcut: Option<String>,
    icon: Option<String>,
    enabled: bool,
    kind: Kind,
}

impl MenuItem {
    fn with(label: &str, command: &str, kind: Kind) -> Self {
        Self {
            label: Mnemonic::parse(label),
            command: command.to_owned(),
            shortcut: None,
            icon: None,
            enabled: true,
            kind,
        }
    }

    /// An entry that reports `command`; `&` marks the mnemonic.
    pub fn action(label: &str, command: &str) -> Self {
        Self::with(label, command, Kind::Action)
    }

    /// An entry with a check mark.
    pub fn check(label: &str, command: &str, checked: bool) -> Self {
        Self::with(label, command, Kind::Check(checked))
    }

    /// An entry with a radio dot, one of a group between separators.
    pub fn radio(label: &str, command: &str, selected: bool) -> Self {
        Self::with(label, command, Kind::Radio(selected))
    }

    pub fn submenu(label: &str, items: Vec<MenuItem>) -> Self {
        Self::with(label, "", Kind::Submenu(items))
    }

    pub fn separator() -> Self {
        Self::with("", "", Kind::Separator)
    }

    /// Shortcut shown right aligned, like `Strg+O`; the menu does not
    /// bind it.
    pub fn shortcut(mut self, shortcut: &str) -> Self {
        self.shortcut = Some(shortcut.to_owned());
        self
    }

    pub fn icon(mut self, icon: &str) -> Self {
        self.icon = Some(icon.to_owned());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn label(&self) -> &str {
        &self.label.text
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    fn is_separator(&self) -> bool {
        self.kind == Kind::Separator
    }

    /// Can be highlighted by the keyboard and chosen.
    fn selectable(&self) -> bool {
        self.enabled && !self.is_separator()
    }

    fn height(&self, m: &Metrics) -> f32 {
        if self.is_separator() {
            SEPARATOR
        } else {
            m.menu_item_height
        }
    }
}

/// Who a chosen command goes to: the widget that opened the first menu, or
/// the application with the first menu as the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Chain {
    first: WidgetId,
    owner: Option<WidgetId>,
}

/// A popup menu. Open it with [`Cx::open_popup`] from a widget or with
/// [`crate::App::open_popup`] from the application.
#[derive(Debug, Clone)]
pub struct Menu {
    offset: f32,
    items: Vec<MenuItem>,
    hot: Option<usize>,
    /// The open submenu and the entry it belongs to.
    sub: Option<(usize, WidgetId)>,
    /// A submenu change waiting for the pointer to rest: open the submenu
    /// of the entry, or close the open one with `None`.
    pending: Option<(Instant, Option<usize>)>,
    chain: Option<Chain>,
    min_width: f32,
    /// Opened from the keyboard: mnemonics are underlined.
    keyboard: bool,
}

impl Menu {
    pub fn new(items: Vec<MenuItem>) -> Self {
        Self {
            items,
            offset: 0.0,
            hot: None,
            sub: None,
            pending: None,
            chain: None,
            min_width: 0.0,
            keyboard: false,
        }
    }

    /// At least this wide, like the combo box it drops down from.
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// Highlight the first entry and underline mnemonics, as when the
    /// menu was opened with the keyboard.
    pub fn keyboard(mut self, keyboard: bool) -> Self {
        self.keyboard = keyboard;
        if keyboard && self.hot.is_none() {
            self.hot = self.step(None, 1);
        }
        self
    }

    /// Highlight an entry when the menu opens (the current combo box
    /// item).
    pub fn highlight(mut self, index: usize) -> Self {
        if self.items.get(index).is_some_and(MenuItem::selectable) {
            self.hot = Some(index);
        }
        self
    }

    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    pub fn hot(&self) -> Option<usize> {
        self.hot
    }

    fn chain(&self, cx: &Cx<'_>) -> Chain {
        self.chain.unwrap_or(Chain {
            first: cx.id(),
            owner: cx.popup_owner(),
        })
    }

    /// Entry rectangles inside the menu rectangle `r`.
    fn rects(&self, r: Rect, m: &Metrics) -> Vec<Rect> {
        let mut y = r.y + PAD - self.offset;
        self.items
            .iter()
            .map(|item| {
                let h = item.height(m);
                let rect = Rect::new(r.x + PAD, y, r.w - 2.0 * PAD, h);
                y += h;
                rect
            })
            .collect()
    }

    fn index_at(&self, cx: &Cx<'_>, pos: Point) -> Option<usize> {
        let m = &cx.theme().metrics;
        self.rects(cx.rect(), m)
            .iter()
            .position(|r| r.contains(pos))
            .filter(|&i| self.items[i].selectable())
    }

    /// Next selectable entry from `from` in steps of `dir`, wrapping.
    fn step(&self, from: Option<usize>, dir: isize) -> Option<usize> {
        let n = self.items.len() as isize;
        if n == 0 {
            return None;
        }
        let mut i = match from {
            Some(i) => i as isize,
            None if dir > 0 => -1,
            None => n,
        };
        for _ in 0..n {
            i = (i + dir).rem_euclid(n);
            if self.items[i as usize].selectable() {
                return Some(i as usize);
            }
        }
        None
    }

    fn set_hot(&mut self, cx: &mut Cx<'_>, hot: Option<usize>) {
        if self.hot != hot {
            if self.keyboard {
                if let Some(row) =
                    hot.and_then(|i| self.rects(cx.rect(), &cx.theme().metrics).get(i).copied())
                {
                    let r = cx.rect();
                    self.offset = (self.offset
                        + (row.bottom() - r.bottom() + PAD).max(0.0)
                        + (row.y - r.y - PAD).min(0.0))
                    .max(0.0);
                }
            }
            self.hot = hot;
            cx.request_paint();
        }
    }

    fn close_sub(&mut self, cx: &mut Cx<'_>) {
        if let Some((_, id)) = self.sub.take() {
            cx.close_popup(id);
        }
    }

    fn open_sub(&mut self, cx: &mut Cx<'_>, index: usize, keyboard: bool) {
        self.pending = None;
        if self.sub.is_some_and(|(i, _)| i == index) {
            return;
        }
        self.close_sub(cx);
        let Some(Kind::Submenu(items)) = self.items.get(index).map(|i| &i.kind) else {
            return;
        };
        if !self.items[index].enabled {
            return;
        }
        let m = &cx.theme().metrics;
        let Some(item) = self.rects(cx.rect(), m).get(index).copied() else {
            return;
        };
        let r = cx.rect();
        // The submenu overlaps the frame a little and its first entry lines
        // up with the entry that opened it.
        let anchor = Rect::new(r.x, item.y - PAD, r.w - 2.0, item.h);
        let mut menu = Menu::new(items.clone()).keyboard(keyboard);
        menu.chain = Some(self.chain(cx));
        let id = cx.open_popup(Box::new(menu), Placement::RightOf(anchor));
        self.sub = Some((index, id));
        cx.request_paint();
    }

    /// Choose an entry: open its submenu or report its command and close
    /// all menus.
    fn choose(&mut self, cx: &mut Cx<'_>, index: usize, keyboard: bool) {
        let Some(item) = self.items.get(index) else {
            return;
        };
        if !item.selectable() {
            return;
        }
        if matches!(item.kind, Kind::Submenu(_)) {
            self.open_sub(cx, index, keyboard);
            return;
        }
        let command = item.command.clone();
        let chain = self.chain(cx);
        // Only the menus: the list may belong to a popup that stays.
        cx.close_popup(chain.first);
        match chain.owner {
            Some(owner) => cx.send(owner, Box::new(MenuCommand(command))),
            None => cx.emit_for(chain.first, ActionKind::Menu(command)),
        }
    }

    fn schedule(&mut self, cx: &mut Cx<'_>, target: Option<usize>) {
        let current = self.sub.map(|(i, _)| i);
        if current == target {
            self.pending = None;
            return;
        }
        if self.pending.is_some_and(|(_, t)| t == target) {
            return;
        }
        self.pending = Some((cx.now() + SUBMENU_DELAY, target));
        cx.animate();
    }

    fn mnemonic(&mut self, cx: &mut Cx<'_>, c: char) -> bool {
        let found = self
            .items
            .iter()
            .position(|i| i.selectable() && i.label.char() == Some(c));
        match found {
            Some(i) => {
                self.set_hot(cx, Some(i));
                self.choose(cx, i, true);
                true
            }
            None => false,
        }
    }

    fn key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        if !k.pressed {
            return Response::Handled;
        }
        self.keyboard = true;
        let chain = self.chain(cx);
        let nested = self.chain.is_some();
        match k.keysym {
            Keysym::DOWN => {
                let hot = self.step(self.hot, 1);
                self.set_hot(cx, hot);
            }
            Keysym::UP => {
                let hot = self.step(self.hot, -1);
                self.set_hot(cx, hot);
            }
            Keysym::HOME => {
                let hot = self.step(None, 1);
                self.set_hot(cx, hot);
            }
            Keysym::END => {
                let hot = self.step(None, -1);
                self.set_hot(cx, hot);
            }
            Keysym::RIGHT => {
                let sub = self
                    .hot
                    .filter(|&i| matches!(self.items[i].kind, Kind::Submenu(_)));
                match sub {
                    Some(i) => self.open_sub(cx, i, true),
                    None => {
                        if let Some(owner) = chain.owner {
                            cx.send(owner, Box::new(MenuNeighbour(1)));
                        }
                    }
                }
            }
            Keysym::LEFT if nested => {
                // Back to the parent menu, which gets the keys again.
                let id = cx.id();
                cx.close_popup(id);
            }
            Keysym::LEFT => {
                if let Some(owner) = chain.owner {
                    cx.send(owner, Box::new(MenuNeighbour(-1)));
                }
            }
            Keysym::RETURN | Keysym::KP_ENTER | Keysym::SPACE => {
                if let Some(i) = self.hot {
                    self.choose(cx, i, true);
                }
            }
            sym => {
                let typed = k
                    .text
                    .as_deref()
                    .and_then(|t| t.chars().next())
                    .or_else(|| sym.letter())
                    .and_then(|c| c.to_lowercase().next());
                match typed {
                    Some(c) if !k.mods.ctrl && self.mnemonic(cx, c) => {}
                    _ => return Response::Ignored,
                }
            }
        }
        cx.request_paint();
        Response::Handled
    }

    fn paint_item(&self, p: &mut Painter<'_>, item: &MenuItem, r: Rect, hot: bool, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        if item.is_separator() {
            let y = (r.y + r.h / 2.0 - 1.0).round();
            p.etched_h(r.x + 4.0, y, r.w - 8.0);
            return;
        }
        let enabled = item.enabled && !cx.disabled;
        let look = theme.selection(true);
        let (color, shadow) = if !enabled {
            (pal.text_disabled, None)
        } else if hot {
            p.plastic(r, m.radius - 1.0, &look);
            (look.text, look.text_shadow)
        } else {
            (pal.text, None)
        };
        let s = m.icon_small;
        let mark = Rect::new(r.x + 4.0, r.y + ((r.h - s) / 2.0).round(), s, s);
        let accent = if hot { pal.white } else { pal.pink };
        let accent = if enabled { accent } else { pal.text_disabled };
        match &item.kind {
            Kind::Check(true) => p.check_mark(mark.inflate(-2.0), accent),
            Kind::Radio(true) => {
                let dot = Rect::new(mark.x + 5.0, mark.y + 5.0, 6.0, 6.0);
                p.round_rect(dot, 3.0, Fill::Solid(accent));
            }
            _ => {
                if let Some(icon) = &item.icon {
                    p.icon(mark, icon, if enabled { 1.0 } else { 0.4 });
                }
            }
        }
        let font = theme.fonts.ui;
        let text = Rect::new(r.x + GUTTER, r.y, r.w - GUTTER - ARROW, r.h);
        p.text_shadowed(text, &item.label.text, font, color, shadow, Align::Start);
        if let (true, Some((_, a, b))) = (self.keyboard || cx.mnemonics, item.label.key) {
            p.underline(text, &item.label.text, (a, b), font, color);
        }
        if let Some(shortcut) = &item.shortcut {
            let dim = if !enabled {
                pal.text_disabled
            } else if hot {
                look.text
            } else {
                pal.text_dim
            };
            p.text(text, shortcut, font, dim, Align::End);
        }
        if matches!(item.kind, Kind::Submenu(_)) {
            let a = Rect::new(r.right() - ARROW + 4.0, r.y, 16.0, r.h);
            p.arrow(a, Direction::Right, 4.0, color);
        }
    }
}

impl Widget for Menu {
    fn speech(&self) -> Option<Speech> {
        let item = self.hot.and_then(|i| self.items.get(i))?;
        let state = match item.kind {
            Kind::Check(on) => on_off(on),
            Kind::Radio(true) => tr("Gewählt"),
            Kind::Submenu(_) => tr("Untermenü"),
            _ => "",
        };
        let state = join([item.label(), state]);
        Some(Speech::new("", tr("Menü"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let theme = cx.theme().clone();
        let m = &theme.metrics;
        let font = theme.fonts.ui;
        let mut label: f32 = 0.0;
        let mut shortcut: f32 = 0.0;
        let mut h = 2.0 * PAD;
        for item in &self.items {
            h += item.height(m);
            label = label.max(cx.text_width(&item.label.text, font).ceil());
            if let Some(s) = &item.shortcut {
                shortcut = shortcut.max(cx.text_width(s, font).ceil());
            }
        }
        let gap = if shortcut > 0.0 { SHORTCUT_GAP } else { 0.0 };
        let w = 2.0 * PAD + GUTTER + label + gap + shortcut + ARROW;
        let w = grid_up(w, m.grid).max(m.menu_min_width).max(self.min_width);
        Size::new(w, h.min(avail.h).min(480.0))
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let r = cx.rect;
        p.shadow(r, 0.0);
        p.raised(r, theme.palette.panel);
        p.push_clip(r);
        let open = self.sub.map(|(i, _)| i);
        for (i, (item, rect)) in self
            .items
            .iter()
            .zip(self.rects(r, &theme.metrics))
            .enumerate()
        {
            if p.visible(rect) {
                let hot = self.hot == Some(i) || open == Some(i);
                self.paint_item(p, item, rect, hot && item.selectable(), cx);
            }
        }
        p.pop_clip();
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) | WidgetEvent::Press { pos, .. }
                if !cx.rect().contains(pos) =>
            {
                Response::Handled
            }
            WidgetEvent::Scroll { pos, delta } => {
                use crate::event::ScrollDelta;
                let m = &cx.theme().metrics;
                let h = self.items.iter().map(|item| item.height(m)).sum::<f32>() + 2.0 * PAD;
                let dy = match delta {
                    ScrollDelta::Lines { y, .. } => y * m.wheel_step,
                    ScrollDelta::Pixels { y, .. } => y,
                };
                self.offset = (self.offset + dy).clamp(0.0, (h - cx.rect().h).max(0.0));
                self.keyboard = false;
                self.pending = None;
                self.close_sub(cx);
                self.hot = self.index_at(cx, pos);
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::PointerMove(pos) => {
                let at = self.index_at(cx, pos);
                if at.is_some() {
                    self.set_hot(cx, at);
                }
                let sub = at.filter(|&i| matches!(self.items[i].kind, Kind::Submenu(_)));
                if at.is_some() {
                    self.schedule(cx, sub);
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                // With a submenu open its entry stays lit, wherever the
                // pointer crossed on the way there.
                let hot = self.sub.map(|(i, _)| i);
                self.set_hot(cx, hot);
                self.pending = None;
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left | MouseButton::Right,
                ..
            } => {
                if let Some(i) = self.index_at(cx, pos) {
                    if matches!(self.items[i].kind, Kind::Submenu(_)) {
                        self.open_sub(cx, i, false);
                    }
                }
                Response::Capture
            }
            WidgetEvent::Release { pos, inside, .. } => {
                if let Some(i) = self.index_at(cx, pos).filter(|_| inside) {
                    if !matches!(self.items[i].kind, Kind::Submenu(_)) {
                        self.choose(cx, i, false);
                    }
                }
                Response::Handled
            }
            WidgetEvent::Key(k) => self.key(cx, &k),
            WidgetEvent::Mnemonic(c) => {
                self.keyboard = true;
                if self.mnemonic(cx, c) {
                    Response::Handled
                } else {
                    Response::Ignored
                }
            }
            WidgetEvent::PopupClosed(id) => {
                if self.sub.is_some_and(|(_, s)| s == id) {
                    self.sub = None;
                    cx.request_paint();
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.items
            .iter()
            .any(|i| i.selectable() && i.label.char() == Some(c))
    }

    fn shows_mnemonics(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        match self.pending {
            Some((at, target)) if now >= at => {
                self.pending = None;
                match target {
                    Some(i) => self.open_sub(cx, i, false),
                    None => self.close_sub(cx),
                }
                false
            }
            Some(_) => true,
            None => false,
        }
    }
}

/// The bar of menu titles at the top of a window.
#[derive(Debug, Clone)]
pub struct MenuBar {
    menus: Vec<(Mnemonic, Vec<MenuItem>)>,
    hover: Option<usize>,
    /// The open menu: its index and popup.
    open: Option<(usize, WidgetId)>,
}

impl MenuBar {
    pub fn new() -> Self {
        Self {
            menus: Vec::new(),
            hover: None,
            open: None,
        }
    }

    /// Add a menu; `&` in the title marks the Alt mnemonic.
    pub fn menu(mut self, title: &str, items: Vec<MenuItem>) -> Self {
        self.menus.push((Mnemonic::parse(title), items));
        self
    }

    pub fn open_menu(&self) -> Option<usize> {
        self.open.map(|(i, _)| i)
    }

    fn title_rects(&self, cx: &mut Cx<'_>) -> Vec<Rect> {
        let font = cx.theme().fonts.ui;
        let pad = cx.theme().metrics.spacing;
        let r = cx.rect();
        let mut x = r.x + PAD;
        let mut out = Vec::with_capacity(self.menus.len());
        for (title, _) in &self.menus {
            let w = (cx.text_width(&title.text, font) + 2.0 * pad).ceil();
            out.push(Rect::new(x, r.y, w, r.h));
            x += w;
        }
        out
    }

    fn open(&mut self, cx: &mut Cx<'_>, index: usize, keyboard: bool) {
        if self.open.is_some_and(|(i, _)| i == index) {
            return;
        }
        if let Some((_, id)) = self.open.take() {
            cx.close_popup(id);
        }
        let Some(anchor) = self.title_rects(cx).get(index).copied() else {
            return;
        };
        let Some((_, items)) = self.menus.get(index) else {
            return;
        };
        let menu = Menu::new(items.clone()).keyboard(keyboard);
        let id = cx.open_popup(Box::new(menu), Placement::Below(anchor));
        self.open = Some((index, id));
        cx.request_paint();
    }
}

impl Default for MenuBar {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for MenuBar {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = cx.theme().metrics.menu_bar_height;
        let w = if avail.w.is_finite() { avail.w } else { 0.0 };
        Size::new(w, h)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        p.fill_gradient(r, &theme.chrome_stops());
        let d = p.dev(r);
        let h = p.hair();
        p.fill_dev(IRect::new(d.x, d.bottom() - h, d.w, h), pal.bevel_dark);
        let font = theme.fonts.ui;
        let mut x = r.x + PAD;
        for (i, (title, _)) in self.menus.iter().enumerate() {
            let w = (p.measure(&title.text, font) + 2.0 * m.spacing).ceil();
            let t = Rect::new(x, r.y + 2.0, w, r.h - 4.0);
            x += w;
            let open = self.open.is_some_and(|(o, _)| o == i);
            let hover = self.hover == Some(i) && !cx.disabled;
            if open || hover {
                let state = VisualState {
                    hover: 1.0,
                    pressed: open,
                    disabled: false,
                };
                p.plastic(t, m.radius, &theme.plastic(PlasticKind::Button, state));
            }
            if open {
                let td = p.dev(t);
                let line = p.px(m.accent_line);
                let inset = p.px(m.radius);
                p.fill_dev(
                    IRect::new(td.x + inset, td.bottom() - h - line, td.w - 2 * inset, line),
                    pal.pink,
                );
            }
            let color = if cx.disabled {
                pal.text_disabled
            } else {
                pal.text
            };
            let shift = if open { 1.0 } else { 0.0 };
            let tr = Rect::new(t.x + m.spacing, t.y + shift, t.w - m.spacing, t.h);
            p.text(tr, &title.text, font, color, Align::Start);
            if let (true, Some((_, a, b))) = (cx.mnemonics, title.key) {
                p.underline(tr, &title.text, (a, b), font, color);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                let at = self.title_rects(cx).iter().position(|r| r.contains(pos));
                if at != self.hover {
                    self.hover = at;
                    cx.request_paint();
                }
                // With a menu open, pointing at another title switches.
                if let (Some(i), true) = (at, self.open.is_some()) {
                    self.open(cx, i, false);
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.hover = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(i) = self.title_rects(cx).iter().position(|r| r.contains(pos)) {
                    self.open(cx, i, false);
                }
                Response::Handled
            }
            WidgetEvent::Mnemonic(c) => {
                let found = self.menus.iter().position(|(t, _)| t.char() == Some(c));
                if let Some(i) = found {
                    self.open(cx, i, true);
                }
                Response::Handled
            }
            WidgetEvent::Message(msg) => {
                if let Some(MenuCommand(command)) = msg.downcast_ref::<MenuCommand>() {
                    cx.emit(ActionKind::Menu(command.clone()));
                } else if let Some(MenuNeighbour(dir)) = msg.downcast_ref::<MenuNeighbour>() {
                    let n = self.menus.len() as i32;
                    if let (Some((i, _)), true) = (self.open, n > 0) {
                        let next = (i as i32 + dir).rem_euclid(n) as usize;
                        self.open(cx, next, true);
                    }
                }
                Response::Handled
            }
            WidgetEvent::PopupClosed(id) => {
                if self.open.is_some_and(|(_, o)| o == id) {
                    self.open = None;
                    cx.request_paint();
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.menus.iter().any(|(t, _)| t.char() == Some(c))
    }

    fn shows_mnemonics(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::{Event, KeyEvent, Modifiers};
    use crate::layout::Flex;
    use crate::theme::Theme;
    use crate::widget::Action;

    fn menu_width(theme: &Theme, items: Vec<MenuItem>) -> f32 {
        let mut app = crate::App::new(theme.clone(), Size::new(600.0, 400.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let id = app.open_popup(Menu::new(items), Placement::At(Point::new(0.0, 0.0)));
        app.render();
        app.rect(id).map_or(0.0, |r| r.w)
    }

    fn file_menu() -> Vec<MenuItem> {
        vec![
            MenuItem::action("&Neu", "new").shortcut("Strg+N"),
            MenuItem::action("Ö&ffnen …", "open").shortcut("Strg+O"),
            MenuItem::separator(),
            MenuItem::submenu(
                "&Zuletzt geöffnet",
                vec![
                    MenuItem::action("brief.txt", "recent-1"),
                    MenuItem::action("liste.txt", "recent-2"),
                ],
            ),
            MenuItem::action("&Drucken", "print").enabled(false),
            MenuItem::check("&Vorschau", "preview", true),
            MenuItem::separator(),
            MenuItem::action("&Beenden", "quit"),
        ]
    }

    fn key(app: &mut App, sym: Keysym, t: Instant) {
        app.handle(Event::Key(KeyEvent::press(sym, Modifiers::NONE)), t);
    }

    fn click(app: &mut App, pos: Point, t: Instant) {
        app.handle(Event::PointerMove(pos), t);
        for pressed in [true, false] {
            app.handle(
                Event::PointerButton {
                    pos,
                    button: MouseButton::Left,
                    pressed,
                },
                t,
            );
        }
    }

    fn menu_commands(actions: &[Action]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|a| match &a.kind {
                ActionKind::Menu(c) => Some(c.clone()),
                _ => None,
            })
            .collect()
    }

    fn bar_app() -> (App, WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(600.0, 400.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::column());
        let bar = app.add_child(
            root,
            MenuBar::new().menu("&Datei", file_menu()).menu(
                "&Ansicht",
                vec![
                    MenuItem::radio("&Liste", "list", true),
                    MenuItem::radio("&Symbole", "icons", false),
                ],
            ),
        );
        app.set_root(root);
        app.render();
        (app, bar)
    }

    #[test]
    fn keyboard_skips_separators_and_disabled_entries() {
        let menu = Menu::new(file_menu());
        assert_eq!(menu.step(None, 1), Some(0));
        assert_eq!(menu.step(Some(1), 1), Some(3));
        assert_eq!(menu.step(Some(3), 1), Some(5));
        assert_eq!(menu.step(Some(0), -1), Some(7));
        assert_eq!(Menu::new(vec![MenuItem::separator()]).step(None, 1), None);
    }

    #[test]
    fn widths_hold_labels_and_shortcuts_on_the_grid() {
        let theme = Theme::default();
        let narrow = menu_width(&theme, vec![MenuItem::action("A", "a")]);
        assert_eq!(narrow, theme.metrics.menu_min_width);
        let wide = menu_width(
            &theme,
            vec![MenuItem::action("Eine ziemlich lange Beschriftung", "a")
                .shortcut("Strg+Umschalt+Q")],
        );
        assert!(wide > narrow && wide % 4.0 == 0.0, "{wide}");
    }

    #[test]
    fn mnemonic_opens_the_menu_and_enter_chooses() {
        let (mut app, bar) = bar_app();
        let t = Instant::now();
        app.handle(Event::Key(KeyEvent::press(Keysym(0x64), Modifiers::ALT)), t);
        assert_eq!(app.popup_count(), 1);
        assert_eq!(
            app.widget::<MenuBar>(bar).and_then(MenuBar::open_menu),
            Some(0)
        );
        key(&mut app, Keysym::DOWN, t);
        key(&mut app, Keysym::RETURN, t);
        assert_eq!(app.popup_count(), 0);
        let actions = app.take_actions();
        assert_eq!(menu_commands(&actions), vec!["open".to_owned()]);
        assert!(actions.iter().all(|a| a.source == bar));
    }

    #[test]
    fn right_and_left_walk_the_bar_and_submenus() {
        let (mut app, bar) = bar_app();
        let t = Instant::now();
        app.handle(Event::Key(KeyEvent::press(Keysym(0x64), Modifiers::ALT)), t);
        // Down twice lands on the submenu entry; Right opens it.
        key(&mut app, Keysym::DOWN, t);
        key(&mut app, Keysym::DOWN, t);
        key(&mut app, Keysym::RIGHT, t);
        assert_eq!(app.popup_count(), 2);
        key(&mut app, Keysym::LEFT, t);
        assert_eq!(app.popup_count(), 1);
        key(&mut app, Keysym::UP, t);
        key(&mut app, Keysym::RIGHT, t);
        assert_eq!(
            app.widget::<MenuBar>(bar).and_then(MenuBar::open_menu),
            Some(1)
        );
        assert_eq!(app.popup_count(), 1);
        key(&mut app, Keysym::ESCAPE, t);
        assert_eq!(app.popup_count(), 0);
        assert_eq!(
            app.widget::<MenuBar>(bar).and_then(MenuBar::open_menu),
            None
        );
    }

    #[test]
    fn submenu_entries_report_to_the_bar() {
        let (mut app, bar) = bar_app();
        let t = Instant::now();
        click(&mut app, Point::new(12.0, 12.0), t);
        assert_eq!(app.popup_count(), 1);
        // Rest on "Zuletzt geöffnet" until the submenu opens.
        let entry = Point::new(40.0, 24.0 + PAD + 2.0 * 24.0 + SEPARATOR + 12.0);
        app.handle(Event::PointerMove(entry), t);
        app.tick(t + Duration::from_millis(300));
        assert_eq!(app.popup_count(), 2);
        let first = app
            .widget::<MenuBar>(bar)
            .and_then(|b| b.open)
            .and_then(|(_, id)| app.rect(id))
            .unwrap_or_default();
        let sub = Point::new(first.right() + 40.0, entry.y);
        click(&mut app, sub, t + Duration::from_millis(400));
        let actions = app.take_actions();
        assert_eq!(menu_commands(&actions), vec!["recent-1".to_owned()]);
        assert!(actions.iter().all(|a| a.source == bar));
        assert_eq!(app.popup_count(), 0);
    }

    #[test]
    fn disabled_entries_and_outside_clicks_choose_nothing() {
        let (mut app, _) = bar_app();
        let t = Instant::now();
        click(&mut app, Point::new(12.0, 12.0), t);
        let print = Point::new(40.0, 24.0 + PAD + 3.0 * 24.0 + SEPARATOR + 12.0);
        click(&mut app, print, t);
        assert_eq!(app.popup_count(), 1);
        click(&mut app, Point::new(500.0, 300.0), t);
        assert_eq!(app.popup_count(), 0);
        assert!(menu_commands(&app.take_actions()).is_empty());
    }

    #[test]
    fn application_menus_report_with_their_own_id() {
        let mut app = App::new(Theme::default(), Size::new(400.0, 300.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::column());
        app.set_root(root);
        let menu = app.open_popup(
            Menu::new(vec![
                MenuItem::action("&Umbenennen", "rename"),
                MenuItem::action("&Löschen", "delete"),
            ]),
            Placement::At(Point::new(100.0, 100.0)),
        );
        app.render();
        let t = Instant::now();
        // A plain letter picks the entry by its mnemonic.
        app.handle(Event::Key(KeyEvent::typed('l')), t);
        let actions = app.take_actions();
        assert_eq!(
            actions,
            vec![Action {
                source: menu,
                kind: ActionKind::Menu("delete".to_owned())
            }]
        );
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The widgets of the login view: the full-screen backdrop with the clock,
//! the plastic card, the user tiles, hints and the bar along the bottom.
//!
//! The widgets only draw and report input; [`crate::screen::Screen`]
//! decides what they show.

use std::time::{Duration, Instant};

use orbit_i18n::tr;
use orbit_kit::event::{KeyEvent, Keysym, MouseButton};
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::{Align, Fill, Painter, Resources};
use orbit_kit::speech::Speech;
use orbit_kit::text::FontSpec;
use orbit_kit::theme::Rgba;
use orbit_kit::tiny_skia::Pixmap;
use orbit_kit::widget::{CursorShape, FocusReason, PaintCx, Response, Widget, WidgetEvent};
use orbit_kit::widgets::label::wrap;
use orbit_kit::{ActionKind, Cx};

use crate::avatar::{self, Picture};

/// Width of the card's content.
pub const CARD_CONTENT: f32 = 320.0;
const CARD_PADDING: f32 = 28.0;
const CARD_RADIUS: f32 = 10.0;
const BAR_HEIGHT: f32 = 40.0;
const TILE_W: f32 = 128.0;
const TILE_H: f32 = 152.0;
const TILE_GAP: f32 = 8.0;
const TILES_PER_ROW: usize = 4;
const TILE_AVATAR: f32 = 96.0;
const BADGE_AVATAR: f32 = 104.0;
/// Length and travel of the shake after a wrong password.
const SHAKE: Duration = Duration::from_millis(440);
const SHAKE_PX: f32 = 14.0;
/// Horizontal offset of the card `t` into the shake: a damped wobble that
/// starts and ends at zero.
pub fn shake_offset(t: Duration) -> f32 {
    if t >= SHAKE {
        return 0.0;
    }
    let x = t.as_secs_f32() / SHAKE.as_secs_f32();
    (x * std::f32::consts::PI * 6.0).sin() * SHAKE_PX * (1.0 - x)
}

/// Size of the big clock for an output of height `h`.
pub fn clock_size(h: f32) -> f32 {
    (h * 0.11).clamp(56.0, 132.0).round()
}

// --- avatars -------------------------------------------------------------

/// A profile picture at the size it was last drawn.
#[derive(Debug, Default)]
pub struct AvatarCache {
    /// Default avatar name, used without a picture.
    pub name: String,
    pub picture: Option<Picture>,
    pixmap: Option<(u32, Pixmap)>,
}

impl AvatarCache {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            picture: None,
            pixmap: None,
        }
    }

    pub fn set_picture(&mut self, picture: Option<Picture>) {
        self.picture = picture;
        self.pixmap = None;
    }

    fn ensure(&mut self, res: &mut Resources, size: u32) {
        if self.pixmap.as_ref().is_some_and(|(s, _)| *s == size) {
            return;
        }
        let pm = match &self.picture {
            Some(p) => p.square(size),
            None => avatar::builtin(res, &self.name, size),
        };
        self.pixmap = pm.map(|pm| (size, pm));
    }
}

/// A square avatar in `r` (a square) with a dark bezel, and a pink border
/// when it has the keyboard focus or is chosen.
fn paint_avatar(p: &mut Painter<'_>, r: Rect, cache: &mut AvatarCache, ring: bool, glow: f32) {
    let pal = p.theme().palette.clone();
    if glow > 0.0 {
        let a = (glow.clamp(0.0, 1.0) * 70.0) as u8;
        let g = r.inflate(8.0);
        p.round_rect(g, 11.0, Fill::Solid(pal.pink.with_alpha(a)));
    }
    if ring {
        let o = r.inflate(5.0);
        p.round_rect(o, 8.0, Fill::Solid(pal.pink));
    }
    let b = r.inflate(3.0);
    p.round_rect(
        b,
        6.0,
        Fill::Vertical(&[(0.0, pal.bevel_light), (1.0, pal.ink)]),
    );
    let size = p.px(r.w).max(1) as u32;
    cache.ensure(p.resources(), size);
    if let Some((_, pm)) = &cache.pixmap {
        p.image(r, pm, 1.0);
    }
}

// --- backdrop --------------------------------------------------------------

/// Root of a login window: background, clock and date; places the card in
/// the middle and the bar at the bottom (children in that order, both
/// optional: screens without input show only background and clock).
pub struct Backdrop {
    time: String,
    date: String,
    shake: Option<Instant>,
    /// Without the card, the clock sits in the middle.
    centered_clock: bool,
    /// Screens without input collect their keys for the one with input.
    keys: Vec<KeyEvent>,
    last_input: Option<Instant>,
}

impl Backdrop {
    pub fn new(time: String, date: String, centered_clock: bool) -> Self {
        Self {
            time,
            date,
            shake: None,
            centered_clock,
            keys: Vec::new(),
            last_input: None,
        }
    }

    /// Keys typed on a screen without card, to pass on.
    pub fn take_keys(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.keys)
    }

    /// When the pointer or a key last reached the background itself.
    pub fn last_input(&self) -> Option<Instant> {
        self.last_input
    }

    pub fn set_time(&mut self, cx: &mut Cx<'_>, time: String, date: String) {
        if time != self.time || date != self.date {
            self.time = time;
            self.date = date;
            cx.request_paint();
        }
    }

    /// Shake the card, unless animations are off.
    pub fn shake(&mut self, cx: &mut Cx<'_>) {
        if cx.theme().animation.enabled {
            self.shake = Some(cx.now());
            cx.animate();
        }
    }

    fn clock_box(&self, r: Rect) -> (Rect, Rect) {
        let size = clock_size(r.h);
        let date_size = (size * 0.24).round().max(16.0);
        let time_h = (size * 1.2).ceil();
        let date_h = (date_size * 1.4).ceil();
        let top = if self.centered_clock {
            r.y + ((r.h - time_h - date_h) / 2.0).round()
        } else {
            r.y + (r.h * 0.09).round().max(24.0)
        };
        (
            Rect::new(r.x, top, r.w, time_h),
            Rect::new(r.x, top + time_h, r.w, date_h),
        )
    }
}

impl Widget for Backdrop {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(
            if avail.w.is_finite() { avail.w } else { 800.0 },
            if avail.h.is_finite() { avail.h } else { 600.0 },
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let kids = cx.children();
        let mut bar_h = if kids.len() > 1 { BAR_HEIGHT } else { 0.0 };
        if let Some(&bar) = kids.get(1) {
            cx.place(bar, Rect::new(rect.x, rect.bottom() - bar_h, rect.w, bar_h));
        }
        // The keyboard on the screen stands on the bar.
        if let Some(&keyboard) = kids.get(2).filter(|k| !cx.is_hidden(**k)) {
            let s = cx.measure(keyboard, Size::new(rect.w, rect.h));
            let x = rect.x + ((rect.w - s.w) / 2.0).max(0.0).round();
            cx.place(
                keyboard,
                Rect::new(x, rect.bottom() - bar_h - s.h, s.w.min(rect.w), s.h),
            );
            bar_h += s.h;
        }
        if let Some(&card) = kids.first() {
            let s = cx.measure(card, Size::new(rect.w - 32.0, rect.h - bar_h));
            let (_, date) = self.clock_box(rect);
            let below = date.bottom() + 16.0;
            let free = rect.bottom() - bar_h - below;
            let y = if free > s.h {
                // A little above the middle of the free area reads as
                // centred, the clock weighs on the top.
                below + ((free - s.h) * 0.42).round()
            } else {
                (rect.bottom() - bar_h - s.h).max(rect.y)
            };
            let offset = self
                .shake
                .map_or(0.0, |t| shake_offset(cx.now().saturating_duration_since(t)));
            let x = rect.x + ((rect.w - s.w) / 2.0).round() + offset.round();
            cx.place(card, Rect::new(x, y, s.w, s.h));
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = theme.palette.clone();
        let r = cx.rect;
        // A shared neutral backdrop, independent of the user's wallpaper.
        p.fill_gradient(r, &[(0.0, pal.ink), (1.0, pal.chrome_top)]);
        let (time_r, date_r) = self.clock_box(r);
        let size = clock_size(r.h);
        let shadow = Some(pal.ink.with_alpha(200));
        p.text_shadowed(
            time_r,
            &self.time,
            FontSpec::display(size, false),
            pal.white,
            shadow,
            Align::Center,
        );
        p.text_shadowed(
            date_r,
            &self.date,
            FontSpec::display((size * 0.24).round().max(16.0), false),
            pal.text,
            shadow,
            Align::Center,
        );
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let shaking = match self.shake {
            Some(t) if now.saturating_duration_since(t) < SHAKE => true,
            Some(_) => {
                self.shake = None;
                false
            }
            None => false,
        };
        cx.request_layout();
        shaking
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        self.last_input = Some(cx.now());
        match event {
            WidgetEvent::Key(k) if self.centered_clock => {
                self.keys.push(k);
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed && k.keysym == Keysym::ESCAPE => {
                cx.emit(ActionKind::Cancelled);
                Response::Handled
            }
            WidgetEvent::PointerMove(_) | WidgetEvent::Press { .. } => Response::Handled,
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        // Only the screens without card take the keyboard themselves.
        self.centered_clock
    }
}

// --- card --------------------------------------------------------------------

/// The dark plastic card; one child, its content.
#[derive(Debug, Default)]
pub struct Card;

impl Widget for Card {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let Some(&content) = cx.children().first() else {
            return Size::ZERO;
        };
        let inner_w = (avail.w - 2.0 * CARD_PADDING).min(CARD_CONTENT);
        let s = cx.measure(content, Size::new(inner_w, f32::INFINITY));
        Size::new(
            s.w.max(inner_w) + 2.0 * CARD_PADDING,
            s.h + 2.0 * CARD_PADDING,
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        if let Some(&content) = cx.children().first() {
            cx.place(content, rect.inflate(-CARD_PADDING));
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let pal = p.theme().palette.clone();
        let r = cx.rect;
        // Soft shadow: rings of falling alpha around and below the card.
        for i in (1..=12).rev() {
            let d = i as f32 * 2.0;
            let s = Rect::new(r.x - d / 2.0, r.y - d / 2.0 + 6.0, r.w + d, r.h + d);
            let a = (18 - i).max(2) as u8;
            p.round_rect(
                s,
                CARD_RADIUS + d / 2.0,
                Fill::Solid(pal.shadow.with_alpha(a)),
            );
        }
        p.round_rect(r, CARD_RADIUS, Fill::Solid(pal.ink));
        let body = r.inflate(-1.0);
        p.round_rect(
            body,
            CARD_RADIUS - 1.0,
            Fill::Vertical(&[
                (0.0, pal.chrome_top.with_alpha(240)),
                (0.45, pal.window.with_alpha(240)),
                (1.0, pal.field.with_alpha(245)),
            ]),
        );
        // Sheen over the upper part and a gloss line along the top edge.
        let sheen = Rect::new(body.x, body.y, body.w, (body.h * 0.35).min(120.0));
        p.round_rect(
            sheen,
            CARD_RADIUS - 1.0,
            Fill::Vertical(&[
                (0.0, pal.white.with_alpha(22)),
                (1.0, pal.white.with_alpha(0)),
            ]),
        );
        let gloss = Rect::new(
            body.x + CARD_RADIUS,
            body.y,
            body.w - 2.0 * CARD_RADIUS,
            1.0,
        );
        p.fill_rect(gloss, pal.white.with_alpha(80));
        let edge = Rect::new(
            body.x + CARD_RADIUS,
            body.bottom() - 1.0,
            body.w - 2.0 * CARD_RADIUS,
            1.0,
        );
        p.fill_rect(edge, pal.bevel_light.with_alpha(90));
    }
}

// --- user tiles ------------------------------------------------------------

/// One user on the tiles.
pub struct Tile {
    pub label: String,
    pub avatar: AvatarCache,
}

/// The users to choose from, in rows of four. Click, Enter or Space report
/// `Selected(Some(index))`; the arrow keys move between tiles.
pub struct UserTiles {
    tiles: Vec<Tile>,
    focus: usize,
    hover: Option<usize>,
    pressed: Option<usize>,
}

impl UserTiles {
    pub fn new(tiles: Vec<Tile>) -> Self {
        Self {
            tiles,
            focus: 0,
            hover: None,
            pressed: None,
        }
    }

    pub fn set_tiles(&mut self, cx: &mut Cx<'_>, tiles: Vec<Tile>) {
        self.tiles = tiles;
        self.focus = self.focus.min(self.tiles.len().saturating_sub(1));
        self.hover = None;
        cx.request_layout();
    }

    pub fn set_picture(&mut self, cx: &mut Cx<'_>, index: usize, picture: Option<Picture>) {
        if let Some(t) = self.tiles.get_mut(index) {
            t.avatar.set_picture(picture);
            cx.request_paint();
        }
    }

    pub fn set_focus_index(&mut self, cx: &mut Cx<'_>, index: usize) {
        if index < self.tiles.len() && index != self.focus {
            self.focus = index;
            cx.request_paint();
        }
    }

    pub fn set_label(&mut self, cx: &mut Cx<'_>, index: usize, label: &str) {
        if let Some(tile) = self.tiles.get_mut(index) {
            label.clone_into(&mut tile.label);
            cx.request_paint();
        }
    }

    pub fn multiple_pages(count: usize) -> bool {
        count > TILES_PER_ROW
    }

    pub fn page_number(&self) -> (usize, usize) {
        (
            1 + self.focus / TILES_PER_ROW,
            self.tiles.len().div_ceil(TILES_PER_ROW),
        )
    }

    fn page(&self) -> std::ops::Range<usize> {
        let start = self.focus / TILES_PER_ROW * TILES_PER_ROW;
        start..(start + TILES_PER_ROW).min(self.tiles.len())
    }

    pub fn next_page(&mut self, cx: &mut Cx<'_>) {
        let end = self.page().end;
        self.set_focus_index(cx, if end == self.tiles.len() { 0 } else { end });
    }

    fn tile_rect(&self, r: Rect, i: usize) -> Rect {
        let in_row = self.page().len();
        let row_w = in_row as f32 * TILE_W + (in_row as f32 - 1.0) * TILE_GAP;
        let x0 = r.x + ((r.w - row_w) / 2.0).round();
        let col = i % TILES_PER_ROW;
        Rect::new(x0 + col as f32 * (TILE_W + TILE_GAP), r.y, TILE_W, TILE_H)
    }

    fn at(&self, r: Rect, pos: Point) -> Option<usize> {
        self.page().find(|&i| self.tile_rect(r, i).contains(pos))
    }

    fn move_focus(&mut self, cx: &mut Cx<'_>, delta: isize) {
        let n = self.tiles.len() as isize;
        if n == 0 {
            return;
        }
        let next = (self.focus as isize + delta).clamp(0, n - 1) as usize;
        self.set_focus_index(cx, next);
    }
}

impl Widget for UserTiles {
    fn speech(&self) -> Option<Speech> {
        let tile = self.tiles.get(self.focus)?;
        Some(Speech::new("", tr("Benutzer"), tile.label.clone()))
    }

    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        let cols = self.tiles.len().clamp(1, TILES_PER_ROW);
        Size::new(
            cols as f32 * TILE_W + (cols as f32 - 1.0) * TILE_GAP,
            TILE_H,
        )
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let pal = p.theme().palette.clone();
        let font = FontSpec::ui_semibold(14.0);
        for i in self.page() {
            let t = self.tile_rect(cx.rect, i);
            let focused = cx.focused && i == self.focus;
            let hovered = self.hover == Some(i);
            if hovered || focused || self.pressed == Some(i) {
                let a = if self.pressed == Some(i) { 150 } else { 90 };
                p.round_rect(t, 8.0, Fill::Solid(pal.hover.with_alpha(a)));
            }
            let av = Rect::new(
                t.x + ((t.w - TILE_AVATAR) / 2.0).round(),
                t.y + 12.0,
                TILE_AVATAR,
                TILE_AVATAR,
            );
            let glow = if hovered { 1.0 } else { 0.0 };
            if let Some(tile) = self.tiles.get_mut(i) {
                paint_avatar(p, av, &mut tile.avatar, focused, glow);
                let name = Rect::new(t.x + 4.0, av.bottom() + 10.0, t.w - 8.0, 22.0);
                p.text_shadowed(
                    name,
                    &tile.label,
                    font,
                    pal.white,
                    Some(pal.ink),
                    Align::Center,
                );
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                let h = self.at(cx.rect(), pos);
                if h != self.hover {
                    self.hover = h;
                    cx.request_paint();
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
                self.pressed = self.at(cx.rect(), pos);
                if let Some(i) = self.pressed {
                    self.focus = i;
                }
                let id = cx.id();
                cx.focus(id, FocusReason::Pointer);
                cx.request_paint();
                Response::Capture
            }
            WidgetEvent::Release {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let hit = self.at(cx.rect(), pos);
                if hit.is_some() && hit == self.pressed {
                    cx.emit(ActionKind::Selected(hit));
                }
                self.pressed = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let previous = self.page_number().0;
                let cols = TILES_PER_ROW;
                match k.keysym {
                    Keysym::LEFT => self.move_focus(cx, -1),
                    Keysym::RIGHT => self.move_focus(cx, 1),
                    Keysym::UP => self.move_focus(cx, -(cols as isize)),
                    Keysym::DOWN => self.move_focus(cx, cols as isize),
                    Keysym::HOME => self.set_focus_index(cx, 0),
                    Keysym::END => {
                        let last = self.tiles.len().saturating_sub(1);
                        self.set_focus_index(cx, last);
                    }
                    s if s.is_enter() || s == Keysym::SPACE => {
                        if !self.tiles.is_empty() {
                            cx.emit(ActionKind::Selected(Some(self.focus)));
                        }
                    }
                    _ => return Response::Ignored,
                }
                let current = self.page_number().0;
                if previous != current {
                    cx.emit(ActionKind::ValueChanged(current as f64));
                }
                Response::Handled
            }
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        !self.tiles.is_empty()
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        CursorShape::Pointer
    }
}

/// The chosen user above the field: avatar and name.
pub struct UserBadge {
    pub label: String,
    pub avatar: AvatarCache,
}

impl Widget for UserBadge {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() {
            avail.w
        } else {
            CARD_CONTENT
        };
        Size::new(w, BADGE_AVATAR + 8.0 + 44.0)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let pal = p.theme().palette.clone();
        let r = cx.rect;
        let av = Rect::new(
            r.x + ((r.w - BADGE_AVATAR) / 2.0).round(),
            r.y + 6.0,
            BADGE_AVATAR,
            BADGE_AVATAR,
        );
        paint_avatar(p, av, &mut self.avatar, false, 0.0);
        let name = Rect::new(r.x, av.bottom() + 10.0, r.w, 36.0);
        p.text_shadowed(
            name,
            &self.label,
            FontSpec::display(24.0, false),
            pal.white,
            Some(pal.ink),
            Align::Center,
        );
    }
}

// --- hints -------------------------------------------------------------------

/// What a hint is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintKind {
    Info,
    Warning,
    Error,
}

/// A line of text with a small icon, wrapped and centred.
pub struct Hint {
    kind: HintKind,
    text: String,
    lines: Vec<String>,
    width: f32,
}

impl Hint {
    pub fn new(kind: HintKind, text: &str) -> Self {
        Self {
            kind,
            text: text.to_owned(),
            lines: Vec::new(),
            width: -1.0,
        }
    }

    pub fn set(&mut self, cx: &mut Cx<'_>, kind: HintKind, text: &str) {
        if self.kind != kind || self.text != text {
            self.kind = kind;
            self.text = text.to_owned();
            self.width = -1.0;
            cx.request_layout();
        }
    }

    fn font() -> FontSpec {
        FontSpec::ui(13.0)
    }

    fn icon(&self) -> &'static str {
        match self.kind {
            HintKind::Info => "dialog-information",
            HintKind::Warning => "dialog-warning",
            HintKind::Error => "dialog-error",
        }
    }
}

const HINT_ICON: f32 = 16.0;

impl Widget for Hint {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() {
            avail.w
        } else {
            CARD_CONTENT
        };
        let text_w = w - HINT_ICON - 6.0;
        if (self.width - text_w).abs() > 0.5 {
            self.lines = wrap(&mut cx.resources().text, &self.text, Self::font(), text_w);
            self.width = text_w;
        }
        let lh = Self::font().line_height();
        Size::new(w, (self.lines.len().max(1) as f32 * lh).max(HINT_ICON))
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let pal = p.theme().palette.clone();
        let font = Self::font();
        let lh = font.line_height();
        let color: Rgba = match self.kind {
            HintKind::Info => pal.text_dim,
            HintKind::Warning => pal.text,
            HintKind::Error => pal.pink_light,
        };
        let r = cx.rect;
        let widest = self
            .lines
            .iter()
            .map(|l| p.measure(l, font))
            .fold(0.0, f32::max);
        let total = HINT_ICON + 6.0 + widest;
        let x0 = r.x + ((r.w - total) / 2.0).max(0.0).round();
        let icon = Rect::new(
            x0,
            r.y + ((lh - HINT_ICON) / 2.0).round(),
            HINT_ICON,
            HINT_ICON,
        );
        p.icon(icon, self.icon(), 1.0);
        for (i, line) in self.lines.iter().enumerate() {
            let lr = Rect::new(
                x0 + HINT_ICON + 6.0,
                r.y + i as f32 * lh,
                r.right() - x0 - HINT_ICON - 6.0,
                lh,
            );
            p.text_shadowed(lr, line, font, color, Some(pal.ink), Align::Start);
        }
    }
}

// --- bottom bar ----------------------------------------------------------------

/// The desktop-style strip along the bottom; one child, its row.
#[derive(Debug, Default)]
pub struct Strip;

impl Widget for Strip {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(if avail.w.is_finite() { avail.w } else { 0.0 }, BAR_HEIGHT)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        if let Some(&row) = cx.children().first() {
            cx.place(
                row,
                Rect::new(rect.x + 12.0, rect.y + 4.0, rect.w - 24.0, rect.h - 8.0),
            );
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        p.panel_bar(cx.rect);
    }
}

// Layers from assets/icons/icons.toml, also available before the user
// icon theme can be read. All layers share a 24 px canvas.
fn paint_battery(p: &mut Painter<'_>, rect: Rect, percent: u8, charging: bool) {
    p.icon(rect, "login_battery", 1.0);
    if percent > 0 {
        p.icon(rect, &format!("login_level_{percent}"), 1.0);
    }
    let face = match percent {
        0..=20 => "login_sad",
        21..=50 => "login_neutral",
        _ => "login_smile",
    };
    p.icon(rect, face, 1.0);
    if charging {
        p.icon(rect, "login_bolt", 1.0);
    }
}

/// An icon with optional text in the bar (keyboard layout, battery,
/// network). Clickable ones report `Clicked`.
pub struct Indicator {
    icon: String,
    text: String,
    clickable: bool,
    hover: bool,
}

impl Indicator {
    pub fn new(icon: &str, text: &str) -> Self {
        Self {
            icon: icon.to_owned(),
            text: text.to_owned(),
            clickable: false,
            hover: false,
        }
    }

    pub fn clickable(mut self, clickable: bool) -> Self {
        self.clickable = clickable;
        self
    }

    pub fn set(&mut self, cx: &mut Cx<'_>, icon: &str, text: &str) {
        if self.icon != icon || self.text != text {
            let resize = self.text != text;
            self.icon = icon.to_owned();
            self.text = text.to_owned();
            if resize {
                cx.request_layout();
            }
            cx.request_paint();
        }
    }
}

impl Widget for Indicator {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let font = cx.theme().fonts.ui_bold;
        let text = if self.text.is_empty() {
            0.0
        } else {
            cx.text_width(&self.text, font).ceil() + 6.0
        };
        Size::new((24.0 + text + 12.0).ceil(), 28.0)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let pal = p.theme().palette.clone();
        let font = p.theme().fonts.ui_bold;
        let r = cx.rect;
        if self.clickable && self.hover {
            p.round_rect(r, 4.0, Fill::Solid(pal.white.with_alpha(24)));
        }
        let icon = Rect::new(r.x + 6.0, r.y + ((r.h - 24.0) / 2.0).round(), 24.0, 24.0);
        if self.icon == "network-offline" {
            p.icon(icon, "network-wired", 1.0);
            p.icon(icon, "login_offline", 1.0);
        } else if let Some(level) = self.icon.strip_prefix("battery-level-") {
            let charging = level.ends_with("-charging");
            let percent = level.trim_end_matches("-charging").parse().unwrap_or(0);
            paint_battery(p, icon, percent, charging);
        } else {
            p.icon(icon, &self.icon, 1.0);
        }
        if !self.text.is_empty() {
            let t = Rect::new(icon.right() + 6.0, r.y, r.right() - icon.right() - 6.0, r.h);
            p.text_shadowed(t, &self.text, font, pal.text, Some(pal.ink), Align::Start);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if !self.clickable {
            return Response::Ignored;
        }
        match event {
            WidgetEvent::PointerEnter | WidgetEvent::PointerLeave => {
                self.hover = matches!(event, WidgetEvent::PointerEnter);
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                button: MouseButton::Left,
                ..
            } => Response::Capture,
            WidgetEvent::Release {
                button: MouseButton::Left,
                inside: true,
                ..
            } => {
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        if self.clickable {
            CursorShape::Pointer
        } else {
            CursorShape::Default
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_shake_starts_and_ends_at_rest() {
        assert_eq!(shake_offset(Duration::ZERO), 0.0);
        assert_eq!(shake_offset(SHAKE), 0.0);
        let peak = (0..44)
            .map(|ms| shake_offset(Duration::from_millis(ms * 10)).abs())
            .fold(0.0, f32::max);
        assert!(peak > SHAKE_PX * 0.6 && peak <= SHAKE_PX);
        let late = shake_offset(SHAKE - Duration::from_millis(20)).abs();
        assert!(late < 2.0, "dies down");
    }

    #[test]
    fn clock_scales_with_the_output() {
        assert_eq!(clock_size(400.0), 56.0);
        assert_eq!(clock_size(1080.0), 119.0);
        assert_eq!(clock_size(2160.0), 132.0);
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Tab views: a strip of tabs over a raised page, one page shown at a time.

use std::time::Instant;

use orbit_i18n::tr;

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::{KeyEvent, Keysym, MouseButton};
use crate::geom::{IRect, Point, Rect, Size};
use crate::painter::{Align, Painter};
use crate::speech::Speech;
use crate::text::Mnemonic;
use crate::theme::Rgba;
use crate::widget::{ActionKind, FocusReason, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::tooltip::grid_up;

/// Room between the page edge and the first tab.
const STRIP_INSET: f32 = 4.0;
/// How much lower unselected tabs start than the selected one.
const LOWER: f32 = 2.0;
/// How far the selected tab reaches over its neighbours on each side.
const WIDEN: f32 = 2.0;
/// Narrowest a tab gets when the strip runs short of room.
const MIN_TAB: f32 = 40.0;

/// Tabs over pages: the children of the widget are the pages, in the order
/// of the titles. Only the selected page is shown; the view keeps room for
/// the largest one so it does not jump when switching.
///
/// Left and Right switch while the strip has the focus; Ctrl+Tab,
/// Ctrl+Shift+Tab, Ctrl+Page Up and Ctrl+Page Down switch from anywhere
/// inside. Switching by the user reports [`ActionKind::Selected`].
pub struct Tabs {
    titles: Vec<Mnemonic>,
    selected: usize,
    hover: Option<usize>,
    fade: Anim,
    /// Tab rectangles of the last layout in window coordinates, before the
    /// selected one is raised and widened.
    rects: Vec<Rect>,
}

impl Tabs {
    pub fn new() -> Self {
        Self {
            titles: Vec::new(),
            selected: 0,
            hover: None,
            fade: Anim::new(0.0),
            rects: Vec::new(),
        }
    }

    /// Add a tab; `&` marks its mnemonic. Its page is the child with the
    /// same index.
    pub fn tab(mut self, title: &str) -> Self {
        self.titles.push(Mnemonic::parse(title));
        self
    }

    /// Add a tab at the end, for a page appended to the children.
    pub fn push_tab(&mut self, cx: &mut Cx<'_>, title: &str) {
        self.titles.push(Mnemonic::parse(title));
        cx.request_layout();
        cx.request_paint();
    }

    /// Remove a tab; the application removes its page.
    pub fn remove_tab(&mut self, cx: &mut Cx<'_>, index: usize) {
        if index >= self.titles.len() {
            return;
        }
        self.titles.remove(index);
        if self.selected > index || self.selected >= self.titles.len() {
            self.selected = self.selected.saturating_sub(1);
        }
        self.hover = None;
        cx.request_layout();
        cx.request_paint();
    }

    pub fn count(&self) -> usize {
        self.titles.len()
    }

    pub fn title(&self, index: usize) -> Option<&str> {
        self.titles.get(index).map(|t| t.text.as_str())
    }

    pub fn set_title(&mut self, cx: &mut Cx<'_>, index: usize, title: &str) {
        if let Some(t) = self.titles.get_mut(index) {
            *t = Mnemonic::parse(title);
            cx.request_layout();
            cx.request_paint();
        }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Show another page; reports nothing.
    pub fn select(&mut self, cx: &mut Cx<'_>, index: usize) {
        if index < self.titles.len() && index != self.selected {
            self.selected = index;
            self.show_selected(cx);
        }
    }

    /// Where a tab is in window coordinates, after the last layout.
    pub fn tab_rect(&self, index: usize) -> Option<Rect> {
        self.rects.get(index).copied()
    }

    fn show_selected(&mut self, cx: &mut Cx<'_>) {
        for (i, c) in cx.children().into_iter().enumerate() {
            cx.set_hidden(c, i != self.selected);
        }
        cx.request_layout();
        cx.request_paint();
    }

    /// Switch on behalf of the user.
    fn choose(&mut self, cx: &mut Cx<'_>, index: usize) {
        if index < self.titles.len() && index != self.selected {
            self.selected = index;
            self.show_selected(cx);
            cx.emit(ActionKind::Selected(Some(index)));
        }
    }

    /// The tab `step` places after the selected one, wrapping around.
    fn cycled(&self, step: isize) -> usize {
        let n = self.titles.len().max(1) as isize;
        (self.selected as isize + step).rem_euclid(n) as usize
    }

    fn tab_at(&self, pos: Point) -> Option<usize> {
        let raised = self.raised_rect();
        if raised.is_some_and(|r| r.contains(pos)) {
            return Some(self.selected);
        }
        self.rects.iter().position(|r| r.contains(pos))
    }

    /// The selected tab: taller and a little wider than the others.
    fn raised_rect(&self) -> Option<Rect> {
        let r = self.rects.get(self.selected)?;
        Some(Rect::new(
            r.x - WIDEN,
            r.y - LOWER,
            r.w + 2.0 * WIDEN,
            r.h + LOWER,
        ))
    }

    /// Natural tab widths: the title plus padding, on the grid.
    fn widths(&self, cx: &mut Cx<'_>) -> Vec<f32> {
        let theme = cx.theme().clone();
        let m = &theme.metrics;
        self.titles
            .iter()
            .map(|t| {
                let text = cx.text_width(&t.text, theme.fonts.ui).ceil();
                grid_up(text + 2.0 * m.control_padding, m.grid).max(MIN_TAB)
            })
            .collect()
    }

    fn key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        let back_tab =
            k.keysym == Keysym::ISO_LEFT_TAB || (k.keysym == Keysym::TAB && k.mods.shift);
        if k.mods.ctrl && !k.mods.alt {
            let step = match k.keysym {
                Keysym::TAB | Keysym::ISO_LEFT_TAB if back_tab => -1,
                Keysym::TAB | Keysym::PAGE_DOWN => 1,
                Keysym::PAGE_UP => -1,
                _ => return Response::Ignored,
            };
            let from_page = !cx.has_focus();
            self.choose(cx, self.cycled(step));
            if from_page {
                // The focused widget went away with its page.
                let id = cx.id();
                cx.focus(id, FocusReason::Keyboard);
            }
            return Response::Handled;
        }
        if !cx.has_focus() || k.mods.alt || k.mods.ctrl || self.titles.is_empty() {
            return Response::Ignored;
        }
        let last = self.titles.len() - 1;
        let target = match k.keysym {
            Keysym::LEFT => self.selected.saturating_sub(1),
            Keysym::RIGHT => (self.selected + 1).min(last),
            Keysym::HOME => 0,
            Keysym::END => last,
            _ => return Response::Ignored,
        };
        self.choose(cx, target);
        Response::Handled
    }

    fn set_hover(&mut self, cx: &mut Cx<'_>, hover: Option<usize>) {
        if hover != self.hover {
            self.hover = hover;
            self.fade = Anim::new(0.0);
            if hover.is_some() {
                let duration = cx.theme().fast();
                if self.fade.set(1.0, cx.now(), duration) {
                    cx.animate();
                }
            }
            cx.request_paint();
        }
    }
}

impl Default for Tabs {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for Tabs {
    fn speech(&self) -> Option<Speech> {
        let title = self.titles.get(self.selected);
        let state = title.map(|t| t.text.clone()).unwrap_or_default();
        Some(Speech::new("", tr("Reiter"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = cx.theme().metrics.clone();
        let strip: f32 = self.widths(cx).iter().sum::<f32>() + 2.0 * STRIP_INSET + 2.0 * WIDEN;
        let extra = Size::new(2.0 * m.padding, 2.0 * m.padding + m.tab_height);
        let inner = Size::new((avail.w - extra.w).max(0.0), (avail.h - extra.h).max(0.0));
        let mut page = Size::ZERO;
        for c in cx.children() {
            let s = cx.measure_hidden(c, inner);
            page = Size::new(page.w.max(s.w), page.h.max(s.h));
        }
        Size::new((page.w + extra.w).max(strip), page.h + extra.h)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let m = cx.theme().metrics.clone();
        let mut widths = self.widths(cx);
        let room = rect.w - 2.0 * STRIP_INSET - 2.0 * WIDEN;
        let total: f32 = widths.iter().sum();
        if total > room && total > 0.0 {
            // Short of room every tab gives up the same share.
            let k = (room / total).max(0.0);
            for w in &mut widths {
                *w = (*w * k).floor().max(MIN_TAB.min(*w));
            }
        }
        let mut x = rect.x + STRIP_INSET + WIDEN;
        let y = rect.y + LOWER;
        self.rects = widths
            .iter()
            .map(|&w| {
                let r = Rect::new(x, y, w, m.tab_height - LOWER);
                x += w;
                r
            })
            .collect();
        self.selected = self.selected.min(self.titles.len().saturating_sub(1));
        let page = Rect::new(
            rect.x,
            rect.y + m.tab_height,
            rect.w,
            (rect.h - m.tab_height).max(0.0),
        );
        let inner = page.inflate(-m.padding);
        for (i, c) in cx.children().into_iter().enumerate() {
            let shown = i == self.selected;
            cx.set_hidden(c, !shown);
            cx.place(c, if shown { inner } else { Rect::ZERO });
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        let page = Rect::new(r.x, r.y + m.tab_height, r.w, (r.h - m.tab_height).max(0.0));
        p.raised(page, pal.panel);
        // Unselected tabs sit back, darker than the page they would open.
        let rest_top = pal.window.mix(pal.raised_mid, 0.35);
        let rest_bottom = pal.window.mix(pal.ink, 0.3);
        let fade = self.fade.value(cx.now);
        p.push_clip(Rect::new(r.x, r.y, r.w, m.tab_height + 1.0));
        for (i, (title, &tr)) in self.titles.iter().zip(&self.rects).enumerate() {
            if i == self.selected {
                continue;
            }
            let lit = if self.hover == Some(i) && !cx.disabled {
                fade
            } else {
                0.0
            };
            let top = rest_top.mix(pal.raised_top, 0.6 * lit);
            p.tab(tr, m.radius, &[(0.0, top), (1.0, rest_bottom)], false);
            let color = if cx.disabled {
                pal.text_disabled
            } else {
                pal.text_dim.mix(pal.text, lit)
            };
            let _ = label(p, tr, title, color, None, cx.mnemonics);
        }
        p.pop_clip();
        let Some(sel) = self.raised_rect() else {
            return;
        };
        let Some(title) = self.titles.get(self.selected) else {
            return;
        };
        let top = pal.panel.mix(pal.white, 0.08);
        p.tab(sel, m.radius, &[(0.0, top), (0.6, pal.panel)], true);
        // Keyboard focus only lifts title and underline a little; a ring
        // around the title would be a second pink shape next to the line.
        let keyboard = cx.focused && cx.focus_visible && !cx.disabled;
        let text_r = Rect::new(sel.x, sel.y + 1.0, sel.w, sel.h - LOWER);
        if !cx.disabled {
            paint_underline(p, sel, text_r, keyboard);
        }
        let (color, shadow) = if cx.disabled {
            (pal.text_disabled, None)
        } else if keyboard {
            (pal.white, Some(pal.ink.with_alpha(200)))
        } else {
            (pal.text, Some(pal.ink.with_alpha(200)))
        };
        let _ = label(p, text_r, title, color, shadow, cx.mnemonics);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hover = self.tab_at(pos).filter(|&i| i != self.selected);
                self.set_hover(cx, hover);
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.set_hover(cx, None);
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => match self.tab_at(pos) {
                Some(i) => {
                    let id = cx.id();
                    cx.focus(id, FocusReason::Pointer);
                    self.choose(cx, i);
                    self.set_hover(cx, None);
                    Response::Handled
                }
                None => Response::Ignored,
            },
            WidgetEvent::Key(k) if k.pressed => self.key(cx, &k),
            WidgetEvent::Mnemonic(c) => {
                let found = self.titles.iter().position(|t| t.char() == Some(c));
                if let Some(i) = found {
                    let id = cx.id();
                    cx.focus(id, FocusReason::Keyboard);
                    self.choose(cx, i);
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
        !self.titles.is_empty()
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.titles.iter().any(|t| t.char() == Some(c))
    }

    fn shows_mnemonics(&self) -> bool {
        self.titles.iter().any(|t| t.key.is_some())
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.fade.running(now)
    }
}

/// Alpha of the underline glow right at the bottom edge, about 60 %.
const GLOW_ALPHA: u8 = 153;
/// The glow with keyboard focus, a little brighter.
const GLOW_ALPHA_FOCUS: u8 = 184;

/// The mark of the selected tab: a crisp pink line along the bottom edge
/// and a pink glow rising from it, fading out at half the title height, so
/// the line seems to shine up behind the text.
fn paint_underline(p: &mut Painter<'_>, sel: Rect, text_r: Rect, keyboard: bool) {
    let theme = p.theme();
    let (pal, m) = (&theme.palette, &theme.metrics);
    let (pink, line_color, glow) = if keyboard {
        (pal.pink, pal.pink.mix(pal.white, 0.3), GLOW_ALPHA_FOCUS)
    } else {
        (pal.pink, pal.pink, GLOW_ALPHA)
    };
    let d = p.dev(sel);
    let h = p.hair();
    // Clear of the bevel lines down the sides.
    let x = d.x + 2 * h;
    let w = d.w - 4 * h;
    let bottom = d.bottom();
    let line = p.px(m.accent_line).max(h);
    let mid = p
        .dev(Rect::new(text_r.x, text_r.y + text_r.h / 2.0, 1.0, 1.0))
        .y;
    let glow_r = IRect::new(x, mid, w, (bottom - line - mid).max(0));
    p.fill_dev_gradient(
        glow_r,
        &[(0.0, pink.with_alpha(0)), (1.0, pink.with_alpha(glow))],
    );
    p.fill_dev(IRect::new(x, bottom - line, w, line), line_color);
}

/// A tab title centred in `r`, with its mnemonic underlined while Alt is
/// held. Returns the area the text covers.
fn label(
    p: &mut Painter<'_>,
    r: Rect,
    title: &Mnemonic,
    color: Rgba,
    shadow: Option<Rgba>,
    mnemonics: bool,
) -> Rect {
    let font = p.theme().fonts.ui;
    let w = p.measure(&title.text, font).ceil();
    let pad = p.theme().metrics.spacing_small;
    let x = (r.x + (r.w - w) / 2.0).round().max(r.x + pad);
    let tr = Rect::new(x, r.y, (r.right() - pad - x).max(0.0), r.h);
    p.text_shadowed(tr, &title.text, font, color, shadow, Align::Start);
    if let (true, Some((_, a, b))) = (mnemonics, title.key) {
        p.underline(tr, &title.text, (a, b), font, color);
    }
    Rect::new(x, r.y, w.min(tr.w), r.h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::Modifiers;
    use crate::geom::Size;
    use crate::layout::Flex;
    use crate::widget::WidgetId;
    use crate::widgets::button::Button;
    use crate::widgets::testkit::{app_with, click, key, kinds, Clock};

    struct View {
        app: App,
        tabs: WidgetId,
        pages: Vec<WidgetId>,
        /// A button on the first page.
        button: WidgetId,
    }

    fn setup() -> View {
        let widget = Tabs::new().tab("&Allgemein").tab("&Erweitert").tab("&Über");
        let (mut app, tabs) = app_with(widget, Size::new(400.0, 300.0));
        let first = app.add_child(tabs, Flex::column());
        let button = app.add_child(first, Button::new("Knopf"));
        let second = app.add_child(tabs, Flex::column());
        for _ in 0..6 {
            app.add_child(second, Button::new("Hoch"));
        }
        let third = app.add_child(tabs, Flex::column());
        app.render();
        View {
            app,
            tabs,
            pages: vec![first, second, third],
            button,
        }
    }

    fn shown(v: &View) -> Vec<bool> {
        v.pages
            .iter()
            .map(|&p| v.app.props(p).is_some_and(|p| !p.hidden))
            .collect()
    }

    fn tabs(v: &View) -> &Tabs {
        v.app
            .widget::<Tabs>(v.tabs)
            .unwrap_or_else(|| panic!("no tabs"))
    }

    fn center(v: &View, i: usize) -> Point {
        tabs(v)
            .tab_rect(i)
            .unwrap_or_else(|| panic!("no tab {i}"))
            .center()
    }

    #[test]
    fn clicking_a_tab_shows_its_page() {
        let mut v = setup();
        let mut t = Clock::new();
        assert_eq!(shown(&v), [true, false, false]);
        let Some(page) = v.app.rect(v.pages[0]) else {
            panic!("no page");
        };
        // The page sits on the panel below the strip, inside the padding.
        assert_eq!(page, Rect::new(12.0, 40.0, 376.0, 248.0));
        let at = center(&v, 1);
        click(&mut v.app, at, t.tick());
        assert_eq!(kinds(&mut v.app), [ActionKind::Selected(Some(1))]);
        assert_eq!(shown(&v), [false, true, false]);
        assert_eq!(v.app.focus(), Some(v.tabs));
        // Clicking the selected tab again reports nothing.
        click(&mut v.app, at, t.tick());
        assert!(kinds(&mut v.app).is_empty());
    }

    #[test]
    fn arrows_switch_while_the_strip_has_the_focus() {
        let mut v = setup();
        let mut t = Clock::new();
        v.app.set_focus(Some(v.tabs));
        let none = Modifiers::NONE;
        key(&mut v.app, Keysym::RIGHT, none, t.tick());
        key(&mut v.app, Keysym::END, none, t.tick());
        key(&mut v.app, Keysym::RIGHT, none, t.tick());
        key(&mut v.app, Keysym::LEFT, none, t.tick());
        assert_eq!(
            kinds(&mut v.app),
            [
                ActionKind::Selected(Some(1)),
                ActionKind::Selected(Some(2)),
                ActionKind::Selected(Some(1))
            ]
        );
        // From inside a page the arrows belong to the page.
        v.app.set_focus(Some(v.button));
        key(&mut v.app, Keysym::LEFT, none, t.tick());
        assert_eq!(tabs(&v).selected(), 1);
    }

    #[test]
    fn ctrl_tab_cycles_from_inside_a_page() {
        let mut v = setup();
        let mut t = Clock::new();
        v.app.set_focus(Some(v.button));
        key(&mut v.app, Keysym::TAB, Modifiers::CTRL, t.tick());
        assert_eq!(tabs(&v).selected(), 1);
        // The focused button went away with its page; the strip has it.
        assert_eq!(v.app.focus(), Some(v.tabs));
        key(&mut v.app, Keysym::PAGE_DOWN, Modifiers::CTRL, t.tick());
        key(&mut v.app, Keysym::PAGE_DOWN, Modifiers::CTRL, t.tick());
        assert_eq!(tabs(&v).selected(), 0);
        let back = Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::NONE
        };
        key(&mut v.app, Keysym::ISO_LEFT_TAB, back, t.tick());
        assert_eq!(tabs(&v).selected(), 2);
        key(&mut v.app, Keysym::PAGE_UP, Modifiers::CTRL, t.tick());
        assert_eq!(shown(&v), [false, true, false]);
        assert_eq!(kinds(&mut v.app).len(), 5);
    }

    #[test]
    fn mnemonics_pick_tabs() {
        let mut v = setup();
        let mut t = Clock::new();
        key(&mut v.app, Keysym(0xfc), Modifiers::ALT, t.tick());
        assert_eq!(kinds(&mut v.app), [ActionKind::Selected(Some(2))]);
        assert_eq!(v.app.focus(), Some(v.tabs));
        assert!(tabs(&v).has_mnemonic('ü'));
    }

    #[test]
    fn room_is_kept_for_the_largest_page() {
        let mut v = setup();
        let size = v
            .app
            .with_widget::<Tabs, _>(v.tabs, |t, cx| {
                t.measure(cx, Size::new(f32::INFINITY, f32::INFINITY))
            })
            .unwrap_or_else(|| panic!("no tabs"));
        // Six buttons of 28 on the hidden second page decide the height.
        let m = v.app.theme().metrics.clone();
        let page = 6.0 * m.control_height;
        assert_eq!(size.h, m.tab_height + 2.0 * m.padding + page);
    }

    #[test]
    fn removing_tabs_keeps_a_valid_selection() {
        let mut v = setup();
        v.app.with_widget::<Tabs, _>(v.tabs, |t, cx| {
            t.select(cx, 2);
            t.remove_tab(cx, 2);
            assert_eq!(t.selected(), 1);
            t.remove_tab(cx, 0);
            assert_eq!(t.selected(), 0);
            assert_eq!(t.title(0), Some("Erweitert"));
            t.set_title(cx, 0, "&Mehr");
            assert!(t.has_mnemonic('m'));
        });
        assert_eq!(kinds(&mut v.app), []);
    }
}

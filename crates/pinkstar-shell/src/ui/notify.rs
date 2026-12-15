// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Notification cards, the stack that holds them and the on-screen
//! display.

use std::time::Instant;

use pinkstar_kit::event::MouseButton;
use pinkstar_kit::geom::{IRect, Point, Rect, Size};
use pinkstar_kit::painter::{Align, Fill, Painter};
use pinkstar_kit::text::FontSpec;
use pinkstar_kit::theme::{PlasticKind, Rgba, VisualState};
use pinkstar_kit::widget::{CursorShape, PaintCx, Response, WidgetEvent};
use pinkstar_kit::{ActionKind, Cx, Widget};

use super::common::{draw_icon, popup_surface, IconRef, Press, Pressed};
use crate::model::markup::{self, Span};

pub const CARD_WIDTH: f32 = 360.0;
/// Room for the shadow and the slide around the cards.
pub const STACK_MARGIN: f32 = 8.0;
pub const CARD_GAP: f32 = 8.0;
const IMAGE: f32 = 48.0;
const PAD: f32 = 12.0;
const HEAD_H: f32 = 20.0;
const BODY_LINES: usize = 4;
const ACTION_H: f32 = 24.0;

fn body_font(theme: &pinkstar_kit::theme::Theme, span: &Span) -> FontSpec {
    if span.bold {
        theme.fonts.ui_bold
    } else {
        theme.fonts.ui
    }
}

/// What a card shows.
#[derive(Debug, Clone, PartialEq)]
pub struct CardView {
    pub id: u32,
    pub app: String,
    pub app_icon: IconRef,
    pub image: Option<IconRef>,
    pub summary: String,
    pub body: Vec<Span>,
    pub time: String,
    pub critical: bool,
}

/// One notification. Children are the action buttons. Emits `Clicked`
/// for the default action (click on the face) and `Menu("close:")` for
/// the close button; `Selected(Some(1))` / `Selected(None)` on hover.
#[derive(Debug)]
pub struct NotificationCard {
    view: CardView,
    close: Press,
    face: Press,
    over_close: bool,
}

impl NotificationCard {
    pub fn new(view: CardView) -> Self {
        Self {
            view,
            close: Press::default(),
            face: Press::default(),
            over_close: false,
        }
    }

    pub fn id(&self) -> u32 {
        self.view.id
    }

    pub fn set_view(&mut self, cx: &mut Cx<'_>, view: CardView) {
        if self.view != view {
            self.view = view;
            cx.request_layout();
            cx.request_paint();
        }
    }

    fn close_rect(r: Rect) -> Rect {
        Rect::new(r.right() - PAD - 16.0, r.y + PAD - 2.0, 16.0, 16.0)
    }

    fn text_x(&self, r: Rect) -> f32 {
        r.x + PAD + IMAGE + 12.0
    }

    fn body_lines(&self, cx: &mut Cx<'_>, width: f32) -> Vec<Vec<markup::Run>> {
        let theme = cx.theme().clone();
        let spans = &self.view.body;
        markup::wrap(spans, width, BODY_LINES, |t, i| {
            let font = spans
                .get(i)
                .map_or(theme.fonts.ui, |s| body_font(&theme, s));
            cx.text_width(t, font)
        })
    }
}

impl Widget for NotificationCard {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let text_w = CARD_WIDTH - 2.0 * PAD - IMAGE - 12.0;
        let lines = if self.view.body.is_empty() {
            0
        } else {
            self.body_lines(cx, text_w).len()
        };
        let lh = cx.theme().fonts.ui.line_height().ceil();
        let text_h = 20.0 + lines as f32 * lh;
        let mut h = PAD + HEAD_H + 4.0 + text_h.max(IMAGE) + PAD;
        if !cx.children().is_empty() {
            h += ACTION_H + 8.0;
        }
        Size::new(CARD_WIDTH, (h / 4.0).ceil() * 4.0)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let kids = cx.children();
        if kids.is_empty() {
            return;
        }
        let n = kids.len() as f32;
        let x0 = self.text_x(rect);
        let avail = rect.right() - PAD - x0;
        let w = ((avail - 6.0 * (n - 1.0)) / n).floor().min(140.0);
        let y = rect.bottom() - PAD - ACTION_H;
        for (i, &k) in kids.iter().enumerate() {
            cx.place(k, Rect::new(x0 + i as f32 * (w + 6.0), y, w, ACTION_H));
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let r = cx.rect;
        popup_surface(p, r);
        if self.view.critical {
            let w = p.px(2.0);
            let d = p.dev(r);
            p.fill_dev(
                IRect::new(d.x + p.px(6.0), d.y, d.w - 2 * p.px(6.0), w),
                pal.pink,
            );
            p.outline_inset(r, theme.metrics.radius_large, 0, pal.pink);
            p.outline_inset(r, theme.metrics.radius_large, 1, pal.pink.with_alpha(160));
        } else if self.face.hover(cx.now) > 0.0 {
            let a = (self.face.hover(cx.now) * 120.0) as u8;
            p.outline_inset(
                r,
                theme.metrics.radius_large,
                1,
                pal.bevel_light.with_alpha(a),
            );
        }
        // Head: app icon, app name, time.
        let head = Rect::new(r.x + PAD, r.y + PAD - 4.0, r.w - 2.0 * PAD - 22.0, HEAD_H);
        draw_icon(
            p,
            Rect::new(head.x, head.y + 2.0, 16.0, 16.0),
            &self.view.app_icon,
            1.0,
        );
        let small = theme.fonts.small;
        let tw = p.measure(&self.view.time, small).ceil();
        p.text(
            Rect::new(head.right() - tw, head.y, tw, head.h),
            &self.view.time,
            small,
            pal.text_dim,
            Align::End,
        );
        p.text(
            Rect::new(head.x + 22.0, head.y, head.w - 30.0 - tw, head.h),
            &self.view.app,
            FontSpec {
                weight: 700,
                ..small
            },
            pal.text_dim,
            Align::Start,
        );
        // Close button: graphite, pink under the pointer like the title bar.
        let cr = Self::close_rect(r);
        let ch = self.close.hover(cx.now);
        if ch > 0.0 || self.close.pressed() {
            let look = theme.plastic(
                PlasticKind::Accent,
                VisualState {
                    hover: 0.0,
                    pressed: self.close.pressed(),
                    disabled: false,
                },
            );
            let mut look = look;
            look.top = look.top.fade(ch.max(0.4));
            look.mid = look.mid.fade(ch.max(0.4));
            look.bottom = look.bottom.fade(ch.max(0.4));
            p.plastic(cr, 3.0, &look);
        }
        let xc = cr.inflate(-4.5);
        let mut pb = pinkstar_kit::tiny_skia::PathBuilder::new();
        pb.move_to(xc.x, xc.y);
        pb.line_to(xc.right(), xc.bottom());
        pb.move_to(xc.right(), xc.y);
        pb.line_to(xc.x, xc.bottom());
        if let Some(path) = pb.finish() {
            let color = if ch > 0.0 { pal.white } else { pal.text_dim };
            p.stroke_path(&path, 1.6, color);
        }
        // Picture and text.
        let top = r.y + PAD + HEAD_H + 4.0;
        let img = Rect::new(r.x + PAD, top, IMAGE, IMAGE);
        let pic = self.view.image.as_ref().unwrap_or(&self.view.app_icon);
        draw_icon(p, img, pic, 1.0);
        let tx = self.text_x(r);
        let tw = r.right() - PAD - tx;
        p.text(
            Rect::new(tx, top - 1.0, tw, 20.0),
            &self.view.summary,
            theme.fonts.ui_bold,
            pal.white,
            Align::Start,
        );
        let spans = self.view.body.clone();
        let lines = markup::wrap(&spans, tw, BODY_LINES, |t, i| {
            let font = spans.get(i).map_or(theme.fonts.ui, |s| body_font(theme, s));
            p.measure(t, font)
        });
        let lh = theme.fonts.ui.line_height().ceil();
        for (li, line) in lines.iter().enumerate() {
            let y = top + 20.0 + li as f32 * lh;
            for run in line {
                let Some(span) = spans.get(run.span) else {
                    continue;
                };
                let font = body_font(theme, span);
                let color = if span.link.is_some() {
                    pal.pink_light
                } else {
                    pal.light_text()
                };
                let w = p.measure(&run.text, font).ceil() + 1.0;
                let rr = Rect::new(tx + run.x, y, w.min(tw - run.x), lh);
                p.text(rr, &run.text, font, color, Align::Start);
                if span.underline {
                    p.underline(rr, &run.text, (0, run.text.len()), font, color);
                }
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let r = cx.rect();
        match &event {
            WidgetEvent::PointerEnter => cx.emit(ActionKind::Selected(Some(1))),
            WidgetEvent::PointerLeave => cx.emit(ActionKind::Selected(None)),
            _ => {}
        }
        let over = match &event {
            WidgetEvent::PointerMove(pos) | WidgetEvent::Press { pos, .. } => {
                Some(Self::close_rect(r).inflate(2.0).contains(*pos))
            }
            WidgetEvent::PointerLeave => Some(false),
            _ => None,
        };
        if let Some(over) = over {
            if over != self.over_close {
                self.over_close = over;
                let e = if over {
                    WidgetEvent::PointerEnter
                } else {
                    WidgetEvent::PointerLeave
                };
                self.close.event(cx, &e);
            }
        }
        let on_close =
            self.over_close || matches!(event, WidgetEvent::Release { .. } if self.close.pressed());
        if on_close {
            if let Pressed::Click(MouseButton::Left) = self.close.event(cx, &event) {
                cx.emit(ActionKind::Menu("close:".into()));
                return Response::Handled;
            }
            if matches!(event, WidgetEvent::Press { .. }) {
                return Response::Capture;
            }
        }
        match self.face.event(cx, &event) {
            Pressed::Click(MouseButton::Left) => {
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            Pressed::Click(MouseButton::Right) | Pressed::Click(MouseButton::Middle) => {
                cx.emit(ActionKind::Menu("close:".into()));
                Response::Handled
            }
            Pressed::Handled(r) => r,
            Pressed::No => Response::Ignored,
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.close.animating(now) || self.face.animating(now)
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        CursorShape::Pointer
    }
}

trait LightText {
    fn light_text(&self) -> Rgba;
}

impl LightText for pinkstar_kit::theme::Palette {
    fn light_text(&self) -> Rgba {
        pinkstar_kit::theme::colors::LIGHT_GRAY
    }
}

/// Cards stacked from the top; the controller sets the offset and slide
/// of each card for the animations.
#[derive(Debug, Default)]
pub struct StackRoot {
    /// Per child: top offset and slide (0 in place, 1 outside).
    placement: Vec<(f32, f32)>,
}

impl StackRoot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_placement(&mut self, cx: &mut Cx<'_>, placement: Vec<(f32, f32)>) {
        if self.placement != placement {
            self.placement = placement;
            cx.request_layout();
            cx.request_paint();
        }
    }
}

impl Widget for StackRoot {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        avail
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        cx.set_clip(Some(rect));
        let kids = cx.children();
        for (i, &k) in kids.iter().enumerate() {
            let (top, slide) = self.placement.get(i).copied().unwrap_or((0.0, 0.0));
            let s = cx.measure(k, Size::new(CARD_WIDTH, f32::INFINITY));
            let x = rect.x + STACK_MARGIN + (slide * (CARD_WIDTH + STACK_MARGIN)).round();
            cx.place(
                k,
                Rect::new(x, rect.y + STACK_MARGIN + top.round(), s.w, s.h),
            );
        }
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}
}

// --- on-screen display ------------------------------------------------

pub const OSD_SIZE: Size = Size::new(300.0, 72.0);

/// Icon, bar and value at the bottom centre; fades as a whole.
#[derive(Debug, Default)]
pub struct OsdView {
    icon: String,
    text: String,
    level: Option<f64>,
    opacity: f32,
}

impl OsdView {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(
        &mut self,
        cx: &mut Cx<'_>,
        icon: &str,
        text: &str,
        level: Option<f64>,
        opacity: f32,
    ) {
        self.icon = icon.to_owned();
        self.text = text.to_owned();
        self.level = level;
        self.opacity = opacity;
        cx.request_paint();
    }
}

impl Widget for OsdView {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(OSD_SIZE.w + 16.0, OSD_SIZE.h + 16.0)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let a = self.opacity.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let theme = p.theme();
        let pal = &theme.palette;
        let r = cx.rect.inflate(-8.0);
        let rad = 10.0;
        p.round_rect(
            r.inflate(3.0),
            rad + 3.0,
            Fill::Solid(Rgba::rgb(0, 0, 0).with_alpha((60.0 * a) as u8)),
        );
        p.round_rect(r, rad, Fill::Solid(pal.ink.fade(0.92 * a)));
        p.round_rect(
            r.inflate(-1.0),
            rad - 1.0,
            Fill::Vertical(&[
                (0.0, Rgba::rgb(0x34, 0x34, 0x3E).fade(0.94 * a)),
                (1.0, Rgba::rgb(0x16, 0x16, 0x1B).fade(0.94 * a)),
            ]),
        );
        let d = p.dev(r.inflate(-1.0));
        let h = p.hair();
        let c = p.px(rad);
        p.fill_dev(
            IRect::new(d.x + c, d.y, d.w - 2 * c, h),
            pal.white.fade(0.35 * a),
        );
        let icon = Rect::new(r.x + 16.0, r.y + (r.h - 40.0) / 2.0, 40.0, 40.0);
        p.icon(icon, &self.icon, a);
        let x = icon.right() + 14.0;
        let w = r.right() - 16.0 - x;
        match self.level {
            Some(level) => {
                let tw = 48.0;
                let track = Rect::new(x, r.y + (r.h - 10.0) / 2.0, w - tw - 8.0, 10.0);
                p.round_rect(track, 5.0, Fill::Solid(pal.ink.fade(a)));
                p.round_rect(track.inflate(-1.0), 4.0, Fill::Solid(pal.field.fade(a)));
                let frac = (level / 1.0).clamp(0.0, 1.0) as f32;
                if frac > 0.0 {
                    let fill = Rect::new(
                        track.x + 1.0,
                        track.y + 1.0,
                        ((track.w - 2.0) * frac).max(8.0),
                        track.h - 2.0,
                    );
                    let stops = [
                        (0.0, pinkstar_kit::theme::colors::PINK_HOT_TOP.fade(a)),
                        (0.5, pal.pink.fade(a)),
                        (1.0, pal.pink_dark.fade(a)),
                    ];
                    p.round_rect(fill, 4.0, Fill::Vertical(&stops));
                }
                p.text(
                    Rect::new(track.right() + 8.0, r.y, tw, r.h),
                    &self.text,
                    theme.fonts.ui_bold,
                    pal.white.fade(a),
                    Align::End,
                );
            }
            None => {
                p.text(
                    Rect::new(x, r.y, w, r.h),
                    &self.text,
                    FontSpec {
                        size: 16.0,
                        weight: 700,
                        mono: false,
                    },
                    pal.white.fade(a),
                    Align::Start,
                );
            }
        }
    }
}

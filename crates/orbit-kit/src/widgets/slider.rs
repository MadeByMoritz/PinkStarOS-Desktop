// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Sliders and progress bars: sunken tracks with a pink fill.

use std::time::{Duration, Instant};

use orbit_i18n::tr;

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::{Keysym, MouseButton, ScrollDelta};
use crate::geom::{Rect, Size};
use crate::painter::Painter;
use crate::speech::Speech;
use crate::theme::{PlasticKind, VisualState};
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

/// Preferred length of sliders and progress bars.
const PREFERRED_LENGTH: f32 = 160.0;
/// One sweep of the busy indicator.
const BUSY_PERIOD: Duration = Duration::from_millis(1600);

/// `value` limited to `min..=max` and snapped to `step` above `min`.
pub fn snap(value: f64, min: f64, max: f64, step: f64) -> f64 {
    let v = value.clamp(min, max);
    if step <= 0.0 {
        return v;
    }
    let snapped = min + ((v - min) / step).round() * step;
    snapped.clamp(min, max)
}

/// A horizontal slider.
#[derive(Debug, Clone)]
pub struct Slider {
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    page: f64,
    hover: Anim,
    /// Grab offset from the thumb centre while dragging.
    drag: Option<f32>,
}

impl Slider {
    pub fn new(min: f64, max: f64, value: f64) -> Self {
        let (min, max) = if max > min {
            (min, max)
        } else {
            (min, min + 1.0)
        };
        let step = (max - min) / 100.0;
        Self {
            value: value.clamp(min, max),
            min,
            max,
            step,
            page: step * 10.0,
            hover: Anim::new(0.0),
            drag: None,
        }
    }

    /// Step of arrow keys and the wheel; Page Up/Down move ten steps.
    pub fn step(mut self, step: f64) -> Self {
        self.step = step.max(0.0);
        self.page = self.step * 10.0;
        self.value = snap(self.value, self.min, self.max, self.step);
        self
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    /// The pointer holds the thumb.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn set_value(&mut self, cx: &mut Cx<'_>, value: f64) {
        let v = snap(value, self.min, self.max, self.step);
        if v != self.value {
            self.value = v;
            cx.request_paint();
        }
    }

    fn change(&mut self, cx: &mut Cx<'_>, value: f64) {
        let before = self.value;
        self.set_value(cx, value);
        if self.value != before {
            cx.emit(ActionKind::ValueChanged(self.value));
        }
    }

    fn fraction(&self) -> f32 {
        ((self.value - self.min) / (self.max - self.min)) as f32
    }

    /// Centre x of the thumb inside `r` for a fraction.
    fn thumb_x(r: Rect, thumb: f32, fraction: f32) -> f32 {
        r.x + thumb / 2.0 + fraction.clamp(0.0, 1.0) * (r.w - thumb).max(0.0)
    }

    fn value_at(&self, r: Rect, thumb: f32, x: f32) -> f64 {
        let span = (r.w - thumb).max(1.0);
        let f = ((x - r.x - thumb / 2.0) / span).clamp(0.0, 1.0);
        self.min + f64::from(f) * (self.max - self.min)
    }

    fn thumb_rect(&self, r: Rect, thumb: f32) -> Rect {
        let cxp = Self::thumb_x(r, thumb, self.fraction());
        Rect::new(
            (cxp - thumb / 2.0).round(),
            r.y + ((r.h - thumb) / 2.0).round(),
            thumb,
            thumb,
        )
    }
}

impl Widget for Slider {
    fn speech(&self) -> Option<Speech> {
        let part = (self.value - self.min) / (self.max - self.min);
        let state = format!("{:.0} %", part * 100.0);
        Some(Speech::new("", tr("Regler"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = cx.theme().metrics.control_height;
        Size::new(PREFERRED_LENGTH.min(avail.w), h)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let m = &theme.metrics;
        let r = cx.rect;
        let t = m.slider_thumb;
        let th = m.slider_track;
        let track = Rect::new(
            r.x + t / 2.0 - th / 2.0,
            r.y + ((r.h - th) / 2.0).round(),
            r.w - t + th,
            th,
        );
        p.sunken(track, th / 2.0, theme.palette.field);
        let thumb = self.thumb_rect(r, t);
        let fill_end = thumb.x + t / 2.0;
        if fill_end > track.x + th / 2.0 {
            let fill = Rect::new(track.x, track.y, (fill_end - track.x).round(), th);
            let look = theme.plastic(
                PlasticKind::Accent,
                VisualState {
                    disabled: cx.disabled,
                    ..VisualState::default()
                },
            );
            p.plastic(fill, th / 2.0, &look);
        }
        let state = VisualState {
            hover: self.hover.value(cx.now),
            pressed: self.drag.is_some(),
            disabled: cx.disabled,
        };
        let glass = theme.plastic(PlasticKind::Glass, state);
        p.plastic(thumb, m.radius, &glass);
        if cx.focus_visible {
            p.focus_ring(thumb, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let r = cx.rect();
        let t = cx.theme().metrics.slider_thumb;
        match event {
            WidgetEvent::PointerEnter | WidgetEvent::PointerLeave => {
                let to = if matches!(event, WidgetEvent::PointerEnter) {
                    1.0
                } else {
                    0.0
                };
                let d = cx.theme().fast();
                if self.hover.set(to, cx.now(), d) {
                    cx.animate();
                }
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let thumb = self.thumb_rect(r, t);
                let centre = thumb.x + t / 2.0;
                if thumb.contains(pos) {
                    self.drag = Some(pos.x - centre);
                } else {
                    // Jump to the click, then keep following the pointer.
                    self.drag = Some(0.0);
                    let v = self.value_at(r, t, pos.x);
                    self.change(cx, v);
                }
                cx.request_paint();
                Response::Capture
            }
            WidgetEvent::PointerMove(pos) => {
                let Some(offset) = self.drag else {
                    return Response::Ignored;
                };
                let v = self.value_at(r, t, pos.x - offset);
                self.change(cx, v);
                Response::Handled
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                self.drag = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Scroll { delta, .. } => {
                let dy = match delta {
                    ScrollDelta::Lines { x, y } => y + x,
                    ScrollDelta::Pixels { x, y } => (y + x) / 48.0,
                };
                if dy == 0.0 {
                    return Response::Ignored;
                }
                // Wheel down means smaller values, like volume sliders.
                let v = self.value - f64::from(dy.signum()) * self.step.max(f64::EPSILON);
                self.change(cx, v);
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let v = match k.keysym {
                    Keysym::LEFT | Keysym::DOWN => self.value - self.step,
                    Keysym::RIGHT | Keysym::UP => self.value + self.step,
                    Keysym::PAGE_DOWN => self.value - self.page,
                    Keysym::PAGE_UP => self.value + self.page,
                    Keysym::HOME => self.min,
                    Keysym::END => self.max,
                    _ => return Response::Ignored,
                };
                self.change(cx, v);
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.hover.running(now)
    }
}

/// A progress bar; `None` shows a busy sweep.
#[derive(Debug, Clone)]
pub struct ProgressBar {
    value: Option<f64>,
    shown: Anim,
    busy_since: Option<Instant>,
}

impl ProgressBar {
    /// `value` from 0.0 to 1.0.
    pub fn new(value: Option<f64>) -> Self {
        let v = value.map(|v| v.clamp(0.0, 1.0));
        Self {
            value: v,
            shown: Anim::new(v.unwrap_or(0.0) as f32),
            busy_since: None,
        }
    }

    pub fn value(&self) -> Option<f64> {
        self.value
    }

    /// Set the progress; the bar glides to the new value.
    pub fn set_value(&mut self, cx: &mut Cx<'_>, value: Option<f64>) {
        let v = value.map(|v| v.clamp(0.0, 1.0));
        if v == self.value {
            return;
        }
        self.value = v;
        if let Some(v) = v {
            let d = cx.theme().slow();
            self.shown.set(v as f32, cx.now(), d);
        }
        cx.animate();
        cx.request_paint();
    }

    fn sweep(&self, now: Instant) -> f32 {
        let since = self.busy_since.unwrap_or(now);
        let t = now.saturating_duration_since(since).as_secs_f32() / BUSY_PERIOD.as_secs_f32();
        let phase = t.fract() * 2.0;
        let x = if phase < 1.0 { phase } else { 2.0 - phase };
        crate::theme::ease_out(x * 0.5) * 2.0 * 0.5 + x * 0.5
    }
}

impl Widget for ProgressBar {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = cx.theme().metrics.progress_height;
        Size::new(PREFERRED_LENGTH.min(avail.w), h)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, _rect: Rect) {
        if self.value.is_none() {
            cx.animate();
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let m = &theme.metrics;
        let r = cx.rect;
        p.sunken(r, m.radius, theme.palette.field);
        let inner = r.inflate(-2.0);
        let look = theme.plastic(
            PlasticKind::Accent,
            VisualState {
                disabled: cx.disabled,
                ..VisualState::default()
            },
        );
        let fill = match self.value {
            Some(_) => {
                let f = self.shown.value(cx.now).clamp(0.0, 1.0);
                let w = (inner.w * f).round();
                (w >= 2.0).then(|| Rect::new(inner.x, inner.y, w, inner.h))
            }
            None => {
                let w = (inner.w / 4.0).round().max(8.0);
                let x = inner.x + ((inner.w - w) * self.sweep(cx.now)).round();
                Some(Rect::new(x, inner.y, w, inner.h))
            }
        };
        if let Some(f) = fill {
            p.plastic(f, (m.radius - 2.0).max(1.0), &look);
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        if self.value.is_none() {
            // A hidden bar has an empty rectangle; it starts again in
            // layout when it is shown.
            self.busy_since.get_or_insert(now);
            return !cx.rect().is_empty();
        }
        self.busy_since = None;
        self.shown.running(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::{Event, KeyEvent, Modifiers};
    use crate::geom::Point;
    use crate::layout::{CrossAlign, Flex};
    use crate::theme::Theme;

    #[test]
    fn snapping() {
        assert_eq!(snap(0.26, 0.0, 1.0, 0.1), 0.30000000000000004);
        assert_eq!(snap(5.0, 0.0, 1.0, 0.1), 1.0);
        assert_eq!(snap(-1.0, 0.0, 1.0, 0.0), 0.0);
    }

    fn app_with(slider: Slider) -> (App, crate::widget::WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(300.0, 100.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::column().cross(CrossAlign::Start));
        let s = app.add_child(root, slider);
        app.set_root(root);
        app.render();
        (app, s)
    }

    #[test]
    fn keys_step_and_jump() {
        let (mut app, s) = app_with(Slider::new(0.0, 10.0, 5.0).step(1.0));
        app.set_focus(Some(s));
        let t = Instant::now();
        let key = |app: &mut App, k| app.handle(Event::Key(KeyEvent::press(k, Modifiers::NONE)), t);
        key(&mut app, Keysym::RIGHT);
        assert_eq!(app.widget::<Slider>(s).map(Slider::value), Some(6.0));
        key(&mut app, Keysym::HOME);
        assert_eq!(app.widget::<Slider>(s).map(Slider::value), Some(0.0));
        key(&mut app, Keysym::PAGE_UP);
        assert_eq!(app.widget::<Slider>(s).map(Slider::value), Some(10.0));
        let changes: Vec<_> = app.take_actions().into_iter().map(|a| a.kind).collect();
        assert_eq!(
            changes,
            [
                ActionKind::ValueChanged(6.0),
                ActionKind::ValueChanged(0.0),
                ActionKind::ValueChanged(10.0)
            ]
        );
    }

    #[test]
    fn click_on_the_track_jumps_and_drags() {
        let (mut app, s) = app_with(Slider::new(0.0, 100.0, 0.0).step(1.0));
        let t = Instant::now();
        let r = app.rect(s).unwrap_or_default();
        let mid = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        app.handle(
            Event::PointerButton {
                pos: mid,
                button: MouseButton::Left,
                pressed: true,
            },
            t,
        );
        assert_eq!(app.widget::<Slider>(s).map(Slider::value), Some(50.0));
        app.handle(Event::PointerMove(Point::new(r.right() + 50.0, mid.y)), t);
        assert_eq!(app.widget::<Slider>(s).map(Slider::value), Some(100.0));
        app.handle(
            Event::PointerButton {
                pos: mid,
                button: MouseButton::Left,
                pressed: false,
            },
            t,
        );
    }

    #[test]
    fn busy_bar_stops_when_hidden() {
        let mut app = App::new(Theme::default(), Size::new(300.0, 100.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::column());
        let bar = app.add_child(root, ProgressBar::new(None));
        app.set_root(root);
        app.render();
        let t = Instant::now();
        app.tick(t);
        assert!(app.animating());
        app.update_props(bar, |p| p.hidden = true);
        app.tick(t + Duration::from_millis(16));
        assert!(!app.animating());
    }
}

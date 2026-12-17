// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The output arrangement: every output as a plastic tile in a sunken
//! field, to be dragged next to the others. A drop snaps to the neighbours
//! and closes gaps, so the desktop stays one piece.

use orbit_kit::app::Cx;
use orbit_kit::event::{Keysym, MouseButton};
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::{Align, Fill, Painter};
use orbit_kit::theme::{PlasticKind, VisualState};
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

use crate::model::display::{self, Fit, Output};

const HEIGHT: f32 = 200.0;
/// Free room around the outputs, also where a tile can be dragged to.
const MARGIN: f32 = 32.0;
/// Snap distance in view pixels.
const SNAP: f32 = 12.0;

#[derive(Debug, Clone, Copy)]
struct Drag {
    index: usize,
    /// Pointer minus the tile's top left corner, in view pixels.
    grab: (f32, f32),
    /// The mapping at the press; kept so the view does not jump around.
    fit: Fit,
    moved: bool,
}

#[derive(Debug, Clone)]
pub struct Arrangement {
    outputs: Vec<Output>,
    /// `None` when the chosen output is not part of the desktop.
    selected: Option<usize>,
    drag: Option<Drag>,
    hover: Option<usize>,
}

impl Arrangement {
    pub fn new(outputs: Vec<Output>, selected: Option<usize>) -> Self {
        Self {
            outputs,
            selected,
            drag: None,
            hover: None,
        }
    }

    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    pub fn set_outputs(&mut self, cx: &mut Cx<'_>, outputs: Vec<Output>, selected: Option<usize>) {
        self.outputs = outputs;
        self.selected = selected.filter(|&i| i < self.outputs.len());
        self.drag = None;
        cx.request_paint();
    }

    fn rects(&self) -> Vec<display::Rect> {
        self.outputs.iter().map(Output::rect).collect()
    }

    fn fit(&self, area: Rect) -> Fit {
        match self.drag {
            Some(d) => d.fit,
            None => {
                let f = display::fit(&self.rects(), area.w, area.h, MARGIN);
                Fit {
                    factor: f.factor,
                    dx: f.dx + area.x,
                    dy: f.dy + area.y,
                }
            }
        }
    }

    fn tile(fit: &Fit, r: display::Rect) -> Rect {
        let (x0, y0) = fit.to_view(r.x, r.y);
        let (x1, y1) = fit.to_view(r.x + r.w, r.y + r.h);
        let (x0, y0, x1, y1) = (x0.round(), y0.round(), x1.round(), y1.round());
        // A hairline gap between touching tiles keeps them apart.
        Rect::new(
            x0 + 1.0,
            y0 + 1.0,
            (x1 - x0 - 2.0).max(0.0),
            (y1 - y0 - 2.0).max(0.0),
        )
    }

    fn at(&self, area: Rect, pos: Point) -> Option<usize> {
        let fit = self.fit(area);
        let rects = self.rects();
        // Topmost first: the selected tile is painted last.
        let mut order: Vec<usize> = (0..rects.len()).collect();
        order.sort_by_key(|&i| Some(i) == self.selected);
        order
            .into_iter()
            .rev()
            .find(|&i| Self::tile(&fit, rects[i]).contains(pos))
    }

    fn choose(&mut self, cx: &mut Cx<'_>, index: usize) {
        if Some(index) != self.selected {
            self.selected = Some(index);
            cx.emit(ActionKind::Selected(Some(index)));
        }
        cx.request_paint();
    }

    /// The dragged output follows the pointer, snapped to the others.
    fn drag_to(&mut self, pos: Point) -> bool {
        let Some(mut d) = self.drag else {
            return false;
        };
        let (x, y) = d.fit.to_desktop(pos.x - d.grab.0, pos.y - d.grab.1);
        let threshold = (SNAP / d.fit.factor.max(0.001)).round() as i32;
        let (x, y) = display::snap(&self.rects(), d.index, x, y, threshold);
        let Some(o) = self.outputs.get_mut(d.index) else {
            return false;
        };
        if (o.x, o.y) == (x, y) {
            return false;
        }
        o.x = x;
        o.y = y;
        d.moved = true;
        self.drag = Some(d);
        true
    }

    /// Settles a dropped output; true when the layout changed.
    fn drop_drag(&mut self) -> bool {
        let Some(d) = self.drag.take() else {
            return false;
        };
        if !d.moved {
            return false;
        }
        let (x, y) = display::settle(&self.rects(), d.index);
        if let Some(o) = self.outputs.get_mut(d.index) {
            o.x = x;
            o.y = y;
        }
        display::normalize(&mut self.outputs);
        true
    }
}

impl Widget for Arrangement {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() { avail.w } else { 480.0 };
        Size::new(w, HEIGHT)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        p.sunken(cx.rect, m.radius, pal.field);
        p.push_clip(cx.rect.inflate(-2.0));
        let fit = self.fit(cx.rect);
        let rects = self.rects();
        let mut order: Vec<usize> = (0..rects.len()).collect();
        order.sort_by_key(|&i| Some(i) == self.selected);
        for i in order {
            let (Some(o), Some(&r)) = (self.outputs.get(i), rects.get(i)) else {
                continue;
            };
            let t = Self::tile(&fit, r);
            let selected = Some(i) == self.selected;
            if selected {
                p.round_rect(t.inflate(2.0), m.radius + 2.0, Fill::Solid(pal.pink));
            }
            let state = VisualState {
                hover: if self.hover == Some(i) { 1.0 } else { 0.0 },
                pressed: self.drag.is_some_and(|d| d.index == i && d.moved),
                disabled: cx.disabled,
            };
            let look = theme.plastic(PlasticKind::Button, state);
            p.plastic(t, m.radius, &look);
            let mid = t.y + (t.h / 2.0).round();
            let name = Rect::new(t.x + 4.0, mid - 18.0, t.w - 8.0, 18.0);
            p.text(name, &o.name, fonts.ui_bold, look.text, Align::Center);
            let detail = format!("{} · {}", o.mode_label(), display::scale_label(o.scale));
            let dr = Rect::new(t.x + 4.0, mid, t.w - 8.0, 16.0);
            p.text(dr, &detail, fonts.small, pal.text_dim, Align::Center);
            if selected && cx.focus_visible {
                p.focus_ring(t.inflate(2.0), m.radius + 2.0);
            }
        }
        p.pop_clip();
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let area = cx.rect();
        match event {
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let Some(i) = self.at(area, pos) else {
                    return Response::Handled;
                };
                self.choose(cx, i);
                let fit = self.fit(area);
                if let Some(&r) = self.rects().get(i) {
                    let t = Self::tile(&fit, r);
                    self.drag = Some(Drag {
                        index: i,
                        grab: (pos.x - t.x + 1.0, pos.y - t.y + 1.0),
                        fit,
                        moved: false,
                    });
                }
                Response::Capture
            }
            WidgetEvent::PointerMove(pos) => {
                if self.drag.is_some() {
                    if self.drag_to(pos) {
                        cx.request_paint();
                    }
                } else {
                    let h = self.at(area, pos);
                    if h != self.hover {
                        self.hover = h;
                        cx.request_paint();
                    }
                }
                Response::Handled
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                if self.drop_drag() {
                    cx.emit(ActionKind::ValueChanged(self.selected.unwrap_or(0) as f64));
                }
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                if self.hover.take().is_some() {
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let n = self.outputs.len();
                if n == 0 {
                    return Response::Ignored;
                }
                let next = match k.keysym {
                    Keysym::LEFT | Keysym::UP => self.selected.map_or(0, |i| i.saturating_sub(1)),
                    Keysym::RIGHT | Keysym::DOWN => self.selected.map_or(0, |i| (i + 1).min(n - 1)),
                    _ => return Response::Ignored,
                };
                self.choose(cx, next);
                Response::Handled
            }
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Ignored
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        !self.outputs.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(name: &str, x: i32, w: i32) -> Output {
        Output {
            name: name.into(),
            description: String::new(),
            x,
            y: 0,
            width: w,
            height: 1000,
            scale: 1.0,
            refresh_mhz: 60_000,
            edid: String::new(),
            enabled: true,
            mirror: None,
            rotation: 0,
            primary: false,
            colours: Default::default(),
            modes: Vec::new(),
        }
    }

    #[test]
    fn a_dragged_output_snaps_and_settles() {
        let mut a = Arrangement::new(vec![output("A", 0, 1000), output("B", 1000, 1000)], Some(1));
        let area = Rect::new(0.0, 0.0, 400.0, HEIGHT);
        let fit = a.fit(area);
        let t = Arrangement::tile(&fit, a.outputs[1].rect());
        a.drag = Some(Drag {
            index: 1,
            grab: (5.0, 5.0),
            fit,
            moved: false,
        });
        // Far below the first output: it lands under it after the drop.
        let below = Point::new(fit.to_view(0, 0).0 + 5.0, t.y + t.h + 40.0);
        assert!(a.drag_to(below));
        assert!(a.drop_drag());
        let b = &a.outputs[1];
        assert_eq!((b.x, b.y), (0, 1000));
        assert_eq!((a.outputs[0].x, a.outputs[0].y), (0, 0));
    }

    #[test]
    fn a_press_without_movement_changes_nothing() {
        let mut a = Arrangement::new(vec![output("A", 0, 1000), output("B", 1000, 1000)], Some(0));
        let fit = a.fit(Rect::new(0.0, 0.0, 400.0, HEIGHT));
        a.drag = Some(Drag {
            index: 0,
            grab: (0.0, 0.0),
            fit,
            moved: false,
        });
        assert!(!a.drop_drag());
        assert_eq!(a.outputs[1].x, 1000);
    }

    #[test]
    fn tiles_are_hit_topmost_first() {
        let a = Arrangement::new(vec![output("A", 0, 1000), output("B", 1000, 1000)], Some(0));
        let area = Rect::new(0.0, 0.0, 400.0, HEIGHT);
        let fit = a.fit(area);
        let (x, y) = fit.to_view(1500, 500);
        assert_eq!(a.at(area, Point::new(x, y)), Some(1));
        assert_eq!(a.at(area, Point::new(1.0, 1.0)), None);
    }
}

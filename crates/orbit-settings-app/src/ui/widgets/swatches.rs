// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A row of colour fields to choose from, for the accent and the
//! background colours. Left and right move the choice like a radio group.

use orbit_i18n::tr;
use orbit_kit::app::Cx;
use orbit_kit::event::{Keysym, MouseButton};
use orbit_kit::geom::{Rect, Size};
use orbit_kit::painter::{Fill, Painter};
use orbit_kit::speech::Speech;
use orbit_kit::theme::Rgba;
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

const FIELD: f32 = 24.0;
const GAP: f32 = 8.0;
/// Room around the fields for the selection ring and the focus ring.
const MARGIN: f32 = 4.0;

#[derive(Debug, Clone)]
pub struct Swatches {
    colors: Vec<Rgba>,
    selected: Option<usize>,
    hover: Option<usize>,
}

impl Swatches {
    pub fn new(colors: Vec<Rgba>, selected: Option<usize>) -> Self {
        Self {
            colors,
            selected,
            hover: None,
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn select(&mut self, cx: &mut Cx<'_>, index: Option<usize>) {
        if self.selected != index {
            self.selected = index;
            cx.request_paint();
        }
    }

    fn field(&self, area: Rect, i: usize) -> Rect {
        Rect::new(
            area.x + MARGIN + i as f32 * (FIELD + GAP),
            area.y + MARGIN,
            FIELD,
            FIELD,
        )
    }

    fn at(&self, area: Rect, x: f32, y: f32) -> Option<usize> {
        (0..self.colors.len()).find(|&i| {
            let f = self.field(area, i).inflate(GAP / 2.0);
            f.contains(orbit_kit::geom::Point::new(x, y))
        })
    }

    fn pick(&mut self, cx: &mut Cx<'_>, i: usize) {
        self.select(cx, Some(i));
        cx.emit(ActionKind::Selected(Some(i)));
    }
}

impl Widget for Swatches {
    fn speech(&self) -> Option<Speech> {
        let state = self.selected.map(|i| {
            tr!(
                "{nummer} von {alle}",
                nummer = i + 1,
                alle = self.colors.len()
            )
        });
        Some(Speech::new("", tr("Farben"), state.unwrap_or_default()))
    }

    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        let n = self.colors.len().max(1) as f32;
        Size::new(
            2.0 * MARGIN + n * FIELD + (n - 1.0) * GAP,
            2.0 * MARGIN + FIELD,
        )
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let pal = &theme.palette;
        for (i, color) in self.colors.iter().enumerate() {
            let r = self.field(cx.rect, i);
            let face = if cx.disabled { color.fade(0.4) } else { *color };
            p.sunken(r, theme.metrics.radius, face);
            // A gloss band over the top half gives the fields the same
            // plastic look as the buttons.
            let gloss = Rect::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, (r.h / 2.0).round() - 1.0);
            p.round_rect(
                gloss,
                theme.metrics.radius - 1.0,
                Fill::Vertical(&[
                    (0.0, pal.white.with_alpha(70)),
                    (1.0, pal.white.with_alpha(10)),
                ]),
            );
            if self.selected == Some(i) {
                p.outline(r.inflate(3.0), theme.metrics.radius + 3.0, pal.white);
                if cx.focus_visible {
                    p.focus_ring(r.inflate(3.0), theme.metrics.radius + 3.0);
                }
            } else if self.hover == Some(i) {
                p.outline(
                    r.inflate(2.0),
                    theme.metrics.radius + 2.0,
                    pal.outline_hover,
                );
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let area = cx.rect();
        match event {
            WidgetEvent::PointerMove(pos) => {
                let h = self.at(area, pos.x, pos.y);
                if h != self.hover {
                    self.hover = h;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                if self.hover.take().is_some() {
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(i) = self.at(area, pos.x, pos.y) {
                    self.pick(cx, i);
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let last = self.colors.len().saturating_sub(1);
                let next = match k.keysym {
                    Keysym::LEFT => self.selected.map_or(0, |s| s.saturating_sub(1)),
                    Keysym::RIGHT => self.selected.map_or(0, |s| (s + 1).min(last)),
                    Keysym::HOME => 0,
                    Keysym::END => last,
                    _ => return Response::Ignored,
                };
                if !self.colors.is_empty() {
                    self.pick(cx, next);
                }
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
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_hit_including_half_the_gap() {
        let s = Swatches::new(vec![Rgba::rgb(0, 0, 0); 3], None);
        let area = Rect::new(0.0, 0.0, 200.0, 32.0);
        assert_eq!(s.at(area, MARGIN + 1.0, MARGIN + 1.0), Some(0));
        assert_eq!(s.at(area, MARGIN + FIELD + GAP + 2.0, 12.0), Some(1));
        assert_eq!(s.at(area, MARGIN + FIELD + 3.0, 12.0), Some(0));
        assert_eq!(s.at(area, 190.0, 12.0), None);
    }
}

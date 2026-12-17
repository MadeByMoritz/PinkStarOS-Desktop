// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A wrapping grid of pictures to pick one from: background previews and
//! user pictures. Pictures arrive later from the worker thread; until then a
//! cell shows its icon or an empty sunken frame.

use std::sync::Arc;

use orbit_i18n::tr;
use orbit_kit::app::Cx;
use orbit_kit::event::{Keysym, MouseButton};
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::{Align, Fill, Painter};
use orbit_kit::speech::Speech;
use orbit_kit::tiny_skia::Pixmap;
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

/// Gap between cells; leaves room for the selection rim.
const GAP: f32 = 12.0;
/// Room outside the first and last cells for the rim and the focus ring.
const MARGIN: f32 = 4.0;
const LABEL: f32 = 20.0;

#[derive(Debug, Clone, Default)]
pub struct Cell {
    pub label: String,
    /// Shown until a picture is set, and for cells without one.
    pub icon: Option<String>,
    pub picture: Option<Arc<Pixmap>>,
}

#[derive(Debug, Clone)]
pub struct ThumbGrid {
    cells: Vec<Cell>,
    cell: Size,
    labels: bool,
    selected: Option<usize>,
    hover: Option<usize>,
    columns: usize,
    drops: bool,
}

/// How many cells of width `cell` fit into `width`.
fn columns_for(width: f32, cell: f32) -> usize {
    if !width.is_finite() {
        return usize::MAX;
    }
    let usable = width - 2.0 * MARGIN + GAP;
    ((usable / (cell + GAP)).floor() as usize).max(1)
}

/// The cell after a navigation key in a grid of `columns`.
pub fn step(key: Keysym, current: Option<usize>, len: usize, columns: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let Some(c) = current else {
        return matches!(
            key,
            Keysym::LEFT | Keysym::RIGHT | Keysym::UP | Keysym::DOWN | Keysym::HOME | Keysym::END
        )
        .then_some(0);
    };
    let cols = columns.max(1);
    Some(match key {
        Keysym::LEFT => c.saturating_sub(1),
        Keysym::RIGHT => (c + 1).min(last),
        Keysym::UP => c.checked_sub(cols).unwrap_or(c),
        Keysym::DOWN if c + cols <= last => c + cols,
        Keysym::DOWN => c,
        Keysym::HOME => 0,
        Keysym::END => last,
        _ => return None,
    })
}

impl ThumbGrid {
    pub fn new(cells: Vec<Cell>, cell: Size, labels: bool) -> Self {
        Self {
            cells,
            cell,
            labels,
            selected: None,
            hover: None,
            columns: 1,
            drops: false,
        }
    }

    /// Accept dropped files and report them as [`ActionKind::Dropped`].
    pub fn accept_drops(mut self) -> Self {
        self.drops = true;
        self
    }

    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    pub fn current(&self) -> Option<usize> {
        self.selected
    }

    pub fn select(&mut self, cx: &mut Cx<'_>, index: Option<usize>) {
        let index = index.filter(|&i| i < self.cells.len());
        if self.selected != index {
            self.selected = index;
            cx.request_paint();
        }
    }

    pub fn set_picture(&mut self, cx: &mut Cx<'_>, index: usize, picture: Option<Arc<Pixmap>>) {
        if let Some(c) = self.cells.get_mut(index) {
            c.picture = picture;
            cx.request_paint();
        }
    }

    fn pitch(&self) -> Size {
        let label = if self.labels { LABEL } else { 0.0 };
        Size::new(self.cell.w + GAP, self.cell.h + label + GAP)
    }

    fn cell_rect(&self, area: Rect, i: usize) -> Rect {
        let cols = self.columns.max(1);
        let pitch = self.pitch();
        Rect::new(
            area.x + MARGIN + (i % cols) as f32 * pitch.w,
            area.y + MARGIN + (i / cols) as f32 * pitch.h,
            self.cell.w,
            self.cell.h,
        )
    }

    fn at(&self, area: Rect, pos: Point) -> Option<usize> {
        (0..self.cells.len()).find(|&i| self.cell_rect(area, i).inflate(GAP / 2.0).contains(pos))
    }

    fn pick(&mut self, cx: &mut Cx<'_>, i: usize) {
        self.select(cx, Some(i));
        cx.emit(ActionKind::Selected(Some(i)));
        let r = self.cell_rect(cx.rect(), i);
        cx.request_paint_rect(r.inflate(GAP));
    }
}

impl Widget for ThumbGrid {
    fn speech(&self) -> Option<Speech> {
        let cell = self.selected.and_then(|i| self.cells.get(i));
        let state = cell.map(|c| c.label.clone()).unwrap_or_default();
        Some(Speech::new("", tr("Bilder"), state))
    }

    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let n = self.cells.len().max(1);
        let cols = columns_for(avail.w, self.cell.w).min(n);
        let rows = n.div_ceil(cols);
        let pitch = self.pitch();
        Size::new(
            2.0 * MARGIN + cols as f32 * pitch.w - GAP,
            2.0 * MARGIN + rows as f32 * pitch.h - GAP,
        )
    }

    fn layout(&mut self, _cx: &mut Cx<'_>, rect: Rect) {
        self.columns = columns_for(rect.w, self.cell.w);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m) = (&theme.palette, &theme.metrics);
        for (i, cell) in self.cells.iter().enumerate() {
            let r = self.cell_rect(cx.rect, i);
            if !p.visible(r.inflate(GAP)) {
                continue;
            }
            let selected = self.selected == Some(i);
            if selected {
                p.round_rect(r.inflate(3.0), m.radius + 3.0, Fill::Solid(pal.pink));
                p.round_rect(r.inflate(1.0), m.radius + 1.0, Fill::Solid(pal.window));
            } else if self.hover == Some(i) && !cx.disabled {
                p.outline(r.inflate(2.0), m.radius + 2.0, pal.outline_hover);
            }
            p.sunken(r, m.radius, pal.field);
            let inner = r.inflate(-2.0);
            let opacity = if cx.disabled { 0.5 } else { 1.0 };
            match (&cell.picture, &cell.icon) {
                (Some(pic), _) => p.image(inner, pic, opacity),
                (None, Some(icon)) => {
                    let side = (inner.w.min(inner.h) * 0.75).floor();
                    let ir = Rect::new(
                        inner.x + ((inner.w - side) / 2.0).round(),
                        inner.y + ((inner.h - side) / 2.0).round(),
                        side,
                        side,
                    );
                    p.icon(ir, icon, opacity);
                }
                (None, None) => {}
            }
            if self.labels {
                let lr = Rect::new(r.x - GAP / 2.0, r.bottom() + 2.0, r.w + GAP, LABEL - 2.0);
                let color = if selected { pal.text } else { pal.text_dim };
                p.text(lr, &cell.label, theme.fonts.small, color, Align::Center);
            }
            if selected && cx.focus_visible {
                p.focus_ring(r.inflate(3.0), m.radius + 3.0);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let area = cx.rect();
        match event {
            WidgetEvent::PointerMove(pos) => {
                let h = self.at(area, pos);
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
                if let Some(i) = self.at(area, pos) {
                    self.pick(cx, i);
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                match step(k.keysym, self.selected, self.cells.len(), self.columns) {
                    Some(i) => {
                        self.pick(cx, i);
                        Response::Handled
                    }
                    None => Response::Ignored,
                }
            }
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Ignored
            }
            // Files dragged from a file manager: the page decides what a
            // dropped picture means.
            WidgetEvent::DragMove(_) | WidgetEvent::DragLeave if self.drops => Response::Handled,
            WidgetEvent::Drop { payload, .. } if self.drops => {
                cx.emit(ActionKind::Dropped(payload, None));
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        !self.cells.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_the_width() {
        assert_eq!(columns_for(2.0 * MARGIN + 100.0, 100.0), 1);
        assert_eq!(columns_for(2.0 * MARGIN + 2.0 * 100.0 + GAP, 100.0), 2);
        assert_eq!(
            columns_for(2.0 * MARGIN + 2.0 * 100.0 + GAP - 1.0, 100.0),
            1
        );
        assert_eq!(columns_for(10.0, 100.0), 1);
    }

    #[test]
    fn arrows_walk_rows_and_columns() {
        assert_eq!(step(Keysym::RIGHT, Some(0), 7, 3), Some(1));
        assert_eq!(step(Keysym::DOWN, Some(1), 7, 3), Some(4));
        assert_eq!(step(Keysym::DOWN, Some(4), 7, 3), Some(4));
        assert_eq!(step(Keysym::DOWN, Some(3), 7, 3), Some(6));
        assert_eq!(step(Keysym::UP, Some(1), 7, 3), Some(1));
        assert_eq!(step(Keysym::END, Some(1), 7, 3), Some(6));
        assert_eq!(step(Keysym::LEFT, None, 7, 3), Some(0));
        assert_eq!(step(Keysym::SPACE, Some(2), 7, 3), None);
    }

    #[test]
    fn cells_wrap_into_rows() {
        let mut g = ThumbGrid::new(vec![Cell::default(); 5], Size::new(100.0, 60.0), true);
        g.columns = 2;
        let area = Rect::new(0.0, 0.0, 300.0, 300.0);
        let r = g.cell_rect(area, 3);
        assert_eq!(r.x, MARGIN + 100.0 + GAP);
        assert_eq!(r.y, MARGIN + 60.0 + LABEL + GAP);
        assert_eq!(g.at(area, Point::new(r.x + 5.0, r.y + 5.0)), Some(3));
    }
}

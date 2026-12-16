// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Symbols other programs put into the bar. They can be dragged between the
//! bar, where they are always visible, and the field behind the arrow.

use std::time::Instant;

use pinkstar_kit::event::MouseButton;
use pinkstar_kit::geom::{Point, Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{DragPayload, PaintCx, Response, WidgetEvent};
use pinkstar_kit::{ActionKind, Cx, Widget};

use super::bar::BarButton;
use super::common::IconRef;

/// Kind of data of a dragged symbol; only the panel takes it.
const MIME: &str = "application/x-pinkstar-tray-item";

/// Sent as `ActionKind::Menu` while a symbol is dragged.
pub const DRAG: &str = "tray-drag";
pub const DRAG_END: &str = "tray-drag-end";
/// Sent by the [`TrayBox`] a symbol was dropped on: `tray-drop:PLACE:KEY`.
const DROP: &str = "tray-drop:";

/// Place and key of a symbol that was dropped.
pub fn dropped(command: &str) -> Option<(usize, &str)> {
    let (place, key) = command.strip_prefix(DROP)?.split_once(':')?;
    Some((place.parse().ok()?, key))
}

/// Whether a drag carries a symbol.
pub fn is_symbol(payload: &DragPayload) -> bool {
    payload.mime == MIME
}

/// What takes a symbol reports this, with the place among its own.
pub fn drop_command(place: usize, key: &str) -> ActionKind {
    ActionKind::Menu(format!("{DROP}{place}:{key}"))
}

/// The button of one program.
#[derive(Debug)]
pub struct TrayButton {
    button: BarButton,
    key: String,
    label: String,
    icon: Option<String>,
    pressed: Option<Point>,
    dragging: bool,
}

impl TrayButton {
    pub fn new(key: &str) -> Self {
        Self {
            button: BarButton::icon(IconRef::named("")),
            key: key.to_owned(),
            label: String::new(),
            icon: None,
            pressed: None,
            dragging: false,
        }
    }

    pub fn set(&mut self, cx: &mut Cx<'_>, icon: IconRef, label: &str) {
        self.icon = match &icon {
            IconRef::Named(name) => Some(name.clone()),
            _ => None,
        };
        label.clone_into(&mut self.label);
        self.button.set_icon(cx, icon);
    }
}

impl Widget for TrayButton {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        self.button.measure(cx, avail)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.button.paint(p, cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match &event {
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => self.pressed = Some(*pos),
            WidgetEvent::PointerMove(pos) if !self.dragging => {
                let far = self.pressed.is_some_and(|from| {
                    (pos.x - from.x).hypot(pos.y - from.y) > cx.theme().metrics.drag_threshold
                });
                if far {
                    self.dragging = true;
                    cx.start_drag(DragPayload {
                        mime: MIME.into(),
                        data: self.key.clone(),
                        label: self.label.clone(),
                        icon: self.icon.clone(),
                    });
                    cx.emit(ActionKind::Menu(DRAG.into()));
                    return Response::Handled;
                }
            }
            WidgetEvent::Release { .. } => {
                self.pressed = None;
                if std::mem::take(&mut self.dragging) {
                    cx.emit(ActionKind::Menu(DRAG_END.into()));
                    let WidgetEvent::Release { pos, button, .. } = event else {
                        return Response::Handled;
                    };
                    return self.button.event(
                        cx,
                        WidgetEvent::Release {
                            pos,
                            button,
                            inside: false,
                        },
                    );
                }
            }
            _ => {}
        }
        self.button.event(cx, event)
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.button.animate(cx, now)
    }
}

/// Holds symbols in rows and takes those that are dropped on it.
#[derive(Debug)]
pub struct TrayBox {
    columns: usize,
    /// Room for at least one symbol, for something to drop on.
    open: bool,
    /// Where a dragged symbol would go.
    place: Option<usize>,
}

const GAP: f32 = 2.0;
const CELL: Size = Size::new(28.0, 32.0);

impl TrayBox {
    /// One row, as in the bar.
    pub fn row() -> Self {
        Self::grid(usize::MAX)
    }

    pub fn grid(columns: usize) -> Self {
        Self {
            columns: columns.max(1),
            open: false,
            place: None,
        }
    }

    pub fn set_open(&mut self, cx: &mut Cx<'_>, open: bool) {
        if self.open != open {
            self.open = open;
            cx.request_layout();
        }
    }

    fn cell(&self, rect: Rect, i: usize) -> Rect {
        let (row, column) = (i / self.columns, i % self.columns);
        Rect::new(
            rect.x + column as f32 * (CELL.w + GAP),
            rect.y + row as f32 * (CELL.h + GAP),
            CELL.w,
            CELL.h,
        )
    }

    /// The gap between two symbols that is closest to `pos`.
    fn place_at(&self, rect: Rect, count: usize, pos: Point) -> usize {
        let column = (((pos.x - rect.x) / (CELL.w + GAP)).round().max(0.0) as usize)
            .min(self.columns.min(count));
        let row = if self.columns < count {
            ((pos.y - rect.y) / (CELL.h + GAP)).floor().max(0.0) as usize
        } else {
            0
        };
        (row * self.columns.min(count) + column).min(count)
    }
}

impl Widget for TrayBox {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let n = cx.children().len().max(usize::from(self.open));
        if n == 0 {
            return Size::ZERO;
        }
        let columns = n.min(self.columns);
        let rows = n.div_ceil(self.columns);
        Size::new(
            columns as f32 * (CELL.w + GAP) - GAP,
            rows as f32 * (CELL.h + GAP) - GAP,
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        for (i, c) in cx.children().into_iter().enumerate() {
            let r = self.cell(rect, i);
            cx.place(c, r);
        }
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let Some(i) = self.place else {
            return;
        };
        let cell = self.cell(cx.rect, i);
        let accent = p.theme().palette.pink;
        p.fill_rect(
            Rect::new(
                (cell.x - GAP).max(cx.rect.x),
                cell.y + 4.0,
                2.0,
                cell.h - 8.0,
            ),
            accent,
        );
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        is_symbol(payload)
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let count = cx.children().len();
        let rect = cx.rect();
        let place = match event {
            WidgetEvent::DragEnter(_) => return Response::Handled,
            WidgetEvent::DragMove(pos) => Some(self.place_at(rect, count, pos)),
            WidgetEvent::DragLeave => None,
            WidgetEvent::Drop { payload, pos } => {
                let place = self.place_at(rect, count, pos);
                cx.emit(drop_command(place, &payload.data));
                None
            }
            _ => return Response::Ignored,
        };
        if place != self.place {
            self.place = place;
            cx.request_paint();
        }
        Response::Handled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_go_to_the_nearest_gap() {
        let r = Rect::new(100.0, 10.0, 200.0, 70.0);
        let at = |b: &TrayBox, n, x, y| b.place_at(r, n, Point::new(x, y));
        let row = TrayBox::row();
        assert_eq!(at(&row, 0, 110.0, 20.0), 0);
        assert_eq!(at(&row, 3, 105.0, 20.0), 0);
        assert_eq!(at(&row, 3, 125.0, 20.0), 1);
        assert_eq!(at(&row, 3, 400.0, 20.0), 3);
        let grid = TrayBox::grid(2);
        assert_eq!(at(&grid, 4, 102.0, 50.0), 2);
        assert_eq!(at(&grid, 3, 190.0, 50.0), 3);
    }

    #[test]
    fn commands_are_read_back() {
        assert_eq!(dropped("tray-drop:2::1.5/Item"), Some((2, ":1.5/Item")));
        assert_eq!(dropped("tray-drop:x:a"), None);
        assert_eq!(dropped(DRAG), None);
    }
}

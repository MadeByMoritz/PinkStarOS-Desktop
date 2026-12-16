// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! One line of a form: a label in a fixed column on the left and the
//! controls on the right. Unlike a flex row it hands the right side its
//! real width, so hints under a control wrap instead of running off.
//!
//! A search hit marks its row: the row takes the focus once, shows the
//! selection look and hands the focus on to its controls with Tab.

use pinkstar_kit::app::Cx;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{PaintCx, Response, Widget, WidgetEvent};

/// Controls with less room than this get the whole row, below the label.
const CONTENT_MIN: f32 = 280.0;
/// Between a label and the controls below it.
const BELOW: f32 = 4.0;

#[derive(Debug, Clone, Copy)]
pub struct FormRow {
    label_width: f32,
    gap: f32,
    marked: bool,
}

impl FormRow {
    pub fn new(label_width: f32, gap: f32) -> Self {
        Self {
            label_width,
            gap,
            marked: false,
        }
    }

    /// Shows the row as the search hit until it loses the focus.
    pub fn mark(&mut self, cx: &mut Cx<'_>) {
        self.marked = true;
        cx.request_paint();
    }

    /// Whether the label stands above the controls.
    fn stacked(&self, width: f32) -> bool {
        width - self.label_width - self.gap < CONTENT_MIN
    }

    /// Width left for the controls in a row `width` wide.
    fn content_width(&self, width: f32) -> f32 {
        if self.stacked(width) {
            return width;
        }
        (width - self.label_width - self.gap).max(0.0)
    }
}

impl Widget for FormRow {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let children = cx.children();
        if self.stacked(avail.w) {
            let room = Size::new(avail.w, f32::INFINITY);
            let sizes: Vec<Size> = children.iter().map(|&c| cx.measure(c, room)).collect();
            let gaps = BELOW * sizes.len().saturating_sub(1) as f32;
            return Size::new(
                sizes.iter().map(|s| s.w).fold(0.0, f32::max),
                sizes.iter().map(|s| s.h).sum::<f32>() + gaps,
            );
        }
        let mut h: f32 = 0.0;
        let mut content_w: f32 = 0.0;
        if let Some(&label) = children.first() {
            h = h.max(
                cx.measure(label, Size::new(self.label_width, f32::INFINITY))
                    .h,
            );
        }
        if let Some(&content) = children.get(1) {
            let width = if avail.w.is_finite() {
                self.content_width(avail.w)
            } else {
                f32::INFINITY
            };
            let s = cx.measure(content, Size::new(width, f32::INFINITY));
            content_w = s.w;
            h = h.max(s.h);
        }
        Size::new(self.label_width + self.gap + content_w, h)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let children = cx.children();
        if self.stacked(rect.w) {
            let mut y = rect.y;
            for child in children {
                let h = cx.measure(child, Size::new(rect.w, f32::INFINITY)).h;
                cx.place(child, Rect::new(rect.x, y, rect.w, h));
                y += h + BELOW;
            }
            return;
        }
        if let Some(&label) = children.first() {
            let h = cx
                .measure(label, Size::new(self.label_width, f32::INFINITY))
                .h;
            cx.place(label, Rect::new(rect.x, rect.y, self.label_width, h));
        }
        if let Some(&content) = children.get(1) {
            let w = self.content_width(rect.w);
            let x = rect.x + self.label_width + self.gap;
            cx.place(content, Rect::new(x, rect.y, w, rect.h));
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        if self.marked {
            let theme = p.theme().clone();
            let look = theme.row_selection(true, cx.window_active);
            p.row_selection(
                cx.rect.inflate(4.0),
                theme.metrics.radius,
                &look,
                false,
                false,
            );
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let WidgetEvent::FocusOut = event {
            if self.marked {
                self.marked = false;
                cx.request_paint();
            }
        }
        Response::Ignored
    }

    fn focusable(&self) -> bool {
        self.marked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_get_what_the_label_leaves() {
        let r = FormRow::new(180.0, 12.0);
        assert_eq!(r.content_width(600.0), 408.0);
        // In a narrow row they go below the label instead.
        assert!(r.stacked(400.0));
        assert_eq!(r.content_width(400.0), 400.0);
    }
}

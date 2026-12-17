// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Tooltips and the label that follows the pointer while dragging.

use crate::app::Cx;
use crate::geom::{Point, Rect, Size};
use crate::painter::{Align, Painter};
use crate::text::TextRenderer;
use crate::theme::Theme;
use crate::widget::{DragPayload, PaintCx, Widget};

/// Round a length up to the 4 px grid.
pub(crate) fn grid_up(v: f32, grid: f32) -> f32 {
    if grid <= 0.0 {
        return v.ceil();
    }
    (v / grid).ceil() * grid
}

/// A small dark box with one line of text, opened by the app when the
/// pointer rests on a widget with a tooltip.
#[derive(Debug, Clone)]
pub struct Tooltip {
    text: String,
}

impl Tooltip {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

impl Widget for Tooltip {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let theme = cx.theme().clone();
        let m = &theme.metrics;
        let w = cx.text_width(&self.text, theme.fonts.ui) + 2.0 * m.spacing;
        Size::new(grid_up(w, m.grid), m.control_height)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        p.shadow(r, 0.0);
        p.raised(r, pal.tooltip);
        let text = Rect::new(r.x + m.spacing, r.y, r.w - 2.0 * m.spacing, r.h);
        p.text(text, &self.text, theme.fonts.ui, pal.text, Align::Start);
    }
}

/// What is painted next to the pointer during a drag.
pub(crate) struct DragLabel<'a> {
    payload: &'a DragPayload,
}

impl<'a> DragLabel<'a> {
    pub(crate) fn new(payload: &'a DragPayload) -> Self {
        Self { payload }
    }

    pub(crate) fn size(&self, text: &mut TextRenderer, theme: &Theme) -> Size {
        let m = &theme.metrics;
        let icon = if self.payload.icon.is_some() {
            m.icon_small + m.spacing_small
        } else {
            0.0
        };
        let w = text.measure(&self.payload.label, theme.fonts.ui) + icon + 2.0 * m.spacing;
        Size::new(grid_up(w, m.grid), m.control_height)
    }

    pub(crate) fn paint(&self, p: &mut Painter<'_>, at: Point) {
        let theme = p.theme();
        let size = {
            let text = &mut p.resources().text;
            self.size(text, theme)
        };
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = Rect::new(at.x, at.y, size.w, size.h);
        p.shadow(r, 0.0);
        p.raised(r, pal.tooltip);
        let mut x = r.x + m.spacing;
        if let Some(icon) = &self.payload.icon {
            let s = m.icon_small;
            p.icon(
                Rect::new(x, r.y + ((r.h - s) / 2.0).round(), s, s),
                icon,
                1.0,
            );
            x += s + m.spacing_small;
        }
        let text = Rect::new(x, r.y, r.right() - m.spacing - x, r.h);
        p.text(
            text,
            &self.payload.label,
            theme.fonts.ui,
            pal.text,
            Align::Start,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_rounding() {
        assert_eq!(grid_up(13.0, 4.0), 16.0);
        assert_eq!(grid_up(16.0, 4.0), 16.0);
        assert_eq!(grid_up(16.2, 0.0), 17.0);
    }
}

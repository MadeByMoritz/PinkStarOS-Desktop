// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Places the categories beside the page. In a narrow window the categories
//! shrink to a strip of icons; searching then takes the whole window until
//! something is chosen.

use pinkstar_kit::app::Cx;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{PaintCx, Widget};

/// Width of the categories with their names.
pub const SIDEBAR_WIDTH: f32 = 272.0;
/// Width of the strip of icons.
pub const STRIP_WIDTH: f32 = 56.0;
/// Windows narrower than this show the strip.
const NARROW: f32 = 680.0;
/// The line between the two.
const LINE: f32 = 1.0;

/// Three children: the categories, a separator and the page.
#[derive(Debug, Clone, Copy, Default)]
pub struct Frame {
    open: bool,
    narrow: bool,
}

impl Frame {
    /// Whether the window shows the strip of icons or the search instead.
    pub fn narrow(&self) -> bool {
        self.narrow
    }

    /// Gives the categories the whole of a narrow window, or ends that.
    pub fn set_open(&mut self, cx: &mut Cx<'_>, open: bool) {
        if self.open != open {
            self.open = open;
            cx.request_layout();
        }
    }

    /// Width of the categories in a window `width` wide.
    fn split(self, width: f32) -> f32 {
        match (width < NARROW, self.open) {
            (false, _) => SIDEBAR_WIDTH,
            (true, false) => STRIP_WIDTH.min(width),
            (true, true) => width,
        }
    }
}

impl Widget for Frame {
    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        // It fills what it gets; the room offered may be endless.
        cx.window_size()
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.narrow = rect.w < NARROW;
        let left = self.split(rect.w);
        let covered = self.narrow && self.open;
        let page = (rect.w - left - LINE).max(0.0);
        let places = [
            Rect::new(rect.x, rect.y, left, rect.h),
            Rect::new(rect.x + left, rect.y, LINE, rect.h),
            Rect::new(rect.x + left + LINE, rect.y, page, rect.h),
        ];
        for (i, (child, place)) in cx.children().into_iter().zip(places).enumerate() {
            cx.set_hidden(child, covered && i > 0);
            cx.place(child, place);
        }
    }
}

/// Two children of which one shows: the first where there is room for it,
/// the second in narrower places.
#[derive(Debug, Clone, Copy)]
pub struct Either {
    width: f32,
}

impl Either {
    pub fn new(width: f32) -> Self {
        Self { width }
    }

    fn shown(self, width: f32) -> usize {
        usize::from(width < self.width)
    }
}

impl Widget for Either {
    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        match cx.children().get(self.shown(avail.w)) {
            Some(&child) => cx.measure_hidden(child, avail),
            None => Size::ZERO,
        }
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let shown = self.shown(rect.w);
        for (i, child) in cx.children().into_iter().enumerate() {
            cx.set_hidden(child, i != shown);
            if i == shown {
                cx.place(child, rect);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_window_keeps_the_room_for_the_page() {
        let shut = Frame::default();
        assert_eq!(shut.split(920.0), SIDEBAR_WIDTH);
        assert_eq!(shut.split(400.0), STRIP_WIDTH);
        let open = Frame { open: true, ..shut };
        assert_eq!(open.split(400.0), 400.0);
        assert_eq!(open.split(920.0), SIDEBAR_WIDTH);
    }

    #[test]
    fn the_wide_form_shows_where_it_fits() {
        assert_eq!(Either::new(120.0).shown(256.0), 0);
        assert_eq!(Either::new(120.0).shown(40.0), 1);
    }
}

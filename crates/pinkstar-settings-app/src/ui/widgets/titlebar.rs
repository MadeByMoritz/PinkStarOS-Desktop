// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A small window drawn with the current theme: title bar, a line of text,
//! a selected row and two buttons. It shows what accent colour and font
//! size do before the user looks at real windows.

use pinkstar_kit::app::Cx;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::{Align, Fill, Painter};
use pinkstar_kit::theme::{PlasticKind, VisualState};
use pinkstar_kit::widget::{PaintCx, Widget};

const MAX_WIDTH: f32 = 420.0;
const TITLE_HEIGHT: f32 = 26.0;
const PAD: f32 = 12.0;

/// The texts in the preview, already in the user's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowPreview {
    title: String,
    text: String,
    row: String,
    confirm: String,
    cancel: String,
}

impl WindowPreview {
    pub fn new(title: &str, text: &str, row: &str, confirm: &str, cancel: &str) -> Self {
        Self {
            title: title.to_owned(),
            text: text.to_owned(),
            row: row.to_owned(),
            confirm: confirm.to_owned(),
            cancel: cancel.to_owned(),
        }
    }
}

/// Height of the window body for a line height of `line`.
fn body_height(line: f32, control: f32) -> f32 {
    PAD + line + 8.0 + line + 4.0 + PAD + control + PAD
}

impl Widget for WindowPreview {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() {
            avail.w.min(MAX_WIDTH)
        } else {
            MAX_WIDTH
        };
        let (line, control) = {
            let t = cx.theme();
            (t.metrics.row_height, t.metrics.control_height)
        };
        Size::new(w, TITLE_HEIGHT + 2.0 + body_height(line, control))
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        let frame = cx.rect;
        p.round_rect(frame, m.radius, Fill::Solid(pal.outline));
        let inner = frame.inflate(-1.0);
        p.push_clip(inner);

        let bar = Rect::new(inner.x, inner.y, inner.w, TITLE_HEIGHT);
        let stops = theme.chrome_stops();
        p.round_rect(bar, 0.0, Fill::Vertical(&stops));
        let icon = Rect::new(bar.x + 6.0, bar.y + 5.0, 16.0, 16.0);
        p.icon(icon, "preferences-system", 1.0);
        let glass = theme.plastic(PlasticKind::Glass, VisualState::default());
        let side = 16.0;
        let mut x = bar.right() - 6.0 - side;
        for _ in 0..3 {
            let b = Rect::new(x, bar.y + 5.0, side, side);
            p.plastic(b, m.radius, &glass);
            x -= side + 4.0;
        }
        let title = Rect::new(
            icon.right() + 6.0,
            bar.y,
            (x - icon.right()).max(0.0),
            bar.h,
        );
        p.text(title, &self.title, fonts.ui_bold, pal.text, Align::Start);
        // The accent line under the title bar of the focused window.
        p.fill_rect(Rect::new(bar.x, bar.bottom(), bar.w, 2.0), pal.pink);

        let body = Rect::new(
            inner.x,
            bar.bottom() + 2.0,
            inner.w,
            inner.bottom() - bar.bottom() - 2.0,
        );
        p.fill_rect(body, pal.window);
        let line = m.row_height;
        let text = Rect::new(body.x + PAD, body.y + PAD, body.w - 2.0 * PAD, line);
        p.text(text, &self.text, fonts.ui, pal.text, Align::Start);
        let row = Rect::new(text.x, text.bottom() + 8.0, text.w, line);
        let look = theme.row_selection(true, true);
        p.row_selection(row, m.radius, &look, false, false);
        p.text(
            Rect::new(row.x + 8.0, row.y, row.w - 16.0, row.h),
            &self.row,
            fonts.ui,
            pal.selection_text,
            Align::Start,
        );

        let width = m.button_min_width.max(88.0);
        let y = row.bottom() + 4.0 + PAD;
        let cancel = Rect::new(body.right() - PAD - width, y, width, m.control_height);
        let confirm = Rect::new(cancel.x - 8.0 - width, y, width, m.control_height);
        let plain = theme.plastic(PlasticKind::Button, VisualState::default());
        for (r, label) in [(confirm, &self.confirm), (cancel, &self.cancel)] {
            p.plastic(r, m.radius, &plain);
            p.text(r, label, fonts.ui, plain.text, Align::Center);
        }
        // The default button carries the accent as an inner ring.
        p.outline_inset(confirm, m.radius, 1, pal.pink);
        p.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_grows_with_the_font() {
        assert!(body_height(28.0, 28.0) > body_height(24.0, 24.0));
        assert_eq!(
            body_height(24.0, 24.0),
            12.0 + 24.0 + 8.0 + 24.0 + 4.0 + 12.0 + 24.0 + 12.0
        );
    }
}

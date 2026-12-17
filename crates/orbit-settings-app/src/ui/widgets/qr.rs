// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A QR code, dark on white so every camera reads it.

use orbit_kit::app::Cx;
use orbit_kit::geom::{Rect, Size};
use orbit_kit::painter::Painter;
use orbit_kit::theme::Rgba;
use orbit_kit::widget::{PaintCx, Widget};
use qrcodegen::{QrCode, QrCodeEcc};

/// Empty cells around the code, which readers need.
const QUIET: i32 = 4;
const SIDE: f32 = 200.0;

pub struct QrView {
    code: Option<QrCode>,
}

impl QrView {
    /// Shows `text`; one too long for a code leaves the place empty.
    pub fn new(text: &str) -> Self {
        Self {
            code: QrCode::encode_text(text, QrCodeEcc::Medium).ok(),
        }
    }
}

impl Widget for QrView {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let side = SIDE.min(avail.w);
        Size::new(side, side)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let r = cx.rect;
        p.fill_rect(r, Rgba::rgb(255, 255, 255));
        let Some(code) = &self.code else { return };
        let cell = r.w / (code.size() + 2 * QUIET) as f32;
        let at = |n: i32| (n + QUIET) as f32 * cell;
        for y in 0..code.size() {
            for x in 0..code.size() {
                if code.get_module(x, y) {
                    let place = Rect::new(r.x + at(x), r.y + at(y), cell, cell);
                    p.fill_rect(place, Rgba::rgb(0, 0, 0));
                }
            }
        }
    }
}

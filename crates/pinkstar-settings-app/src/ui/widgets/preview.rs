// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A cut-out of the screen with the panel at its real height: start
//! button, two windows, tray and the clock as the panel will show it.

use pinkstar_i18n::tr;
use pinkstar_kit::app::Cx;
use pinkstar_kit::geom::{Point, Rect, Size};
use pinkstar_kit::painter::{Align, Fill, Painter};
use pinkstar_kit::theme::{PlasticKind, VisualState};
use pinkstar_kit::widget::{PaintCx, Widget};

const HEIGHT: f32 = 152.0;
const MAX_WIDTH: f32 = 560.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub top: bool,
    /// Panel height in logical pixels.
    pub height: u32,
    pub time: String,
    pub date: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PanelPreview {
    look: Look,
}

/// Where the panel lies in a preview of height `h`.
fn panel_rect(area: Rect, look: &Look) -> Rect {
    let ph = (look.height as f32).min(area.h - 16.0).max(16.0);
    let y = if look.top { area.y } else { area.bottom() - ph };
    Rect::new(area.x, y, area.w, ph)
}

impl PanelPreview {
    pub fn new(look: Look) -> Self {
        Self { look }
    }

    pub fn set(&mut self, cx: &mut Cx<'_>, look: Look) {
        if self.look != look {
            self.look = look;
            cx.request_paint();
        }
    }
}

impl Widget for PanelPreview {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() {
            avail.w.min(MAX_WIDTH)
        } else {
            MAX_WIDTH
        };
        Size::new(w, HEIGHT)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        let area = cx.rect;
        p.sunken(area, m.radius, pal.ink);
        let screen = area.inflate(-2.0);
        p.push_clip(screen);
        p.fill_gradient(screen, &[(0.0, pal.ink), (1.0, pal.window)]);
        let bar = panel_rect(screen, &self.look);
        let stops = theme.chrome_stops();
        p.round_rect(bar, 0.0, Fill::Vertical(&stops));
        // The edge towards the desktop, as on the real panel.
        let edge_y = if self.look.top {
            bar.bottom() - 1.0
        } else {
            bar.y
        };
        p.fill_rect(Rect::new(bar.x, edge_y, bar.w, 1.0), pal.outline);

        let pad = 4.0;
        let inner_h = bar.h - 2.0 * pad;
        let star = Point::new(bar.x + pad + inner_h / 2.0, bar.y + bar.h / 2.0);
        p.star(star, (inner_h * 0.42).max(6.0), 0.0);

        let normal = theme.plastic(PlasticKind::Button, VisualState::default());
        let mut x = bar.x + 2.0 * pad + inner_h + 4.0;
        for (icon, title, active) in [
            ("system-file-manager", tr("Dateien"), true),
            ("utilities-terminal", "Komet", false),
        ] {
            let b = Rect::new(x, bar.y + pad, 136.0, inner_h);
            let look = if active {
                theme.plastic(
                    PlasticKind::Button,
                    VisualState {
                        pressed: true,
                        ..VisualState::default()
                    },
                )
            } else {
                normal
            };
            p.plastic(b, m.radius, &look);
            let side = (inner_h - 8.0).clamp(12.0, 24.0).floor();
            let ir = Rect::new(b.x + 6.0, b.y + ((b.h - side) / 2.0).round(), side, side);
            p.icon(ir, icon, 1.0);
            let text = Rect::new(ir.right() + 6.0, b.y, b.right() - ir.right() - 12.0, b.h);
            p.text(text, title, fonts.ui, look.text, Align::Start);
            x = b.right() + 4.0;
        }

        let clock_w = 96.0;
        let clock = Rect::new(bar.right() - pad - clock_w, bar.y, clock_w, bar.h);
        let two_lines = self.look.date.is_some() && bar.h >= 32.0;
        match (&self.look.date, two_lines) {
            (Some(date), true) => {
                let mid = bar.y + (bar.h / 2.0).round();
                let t = Rect::new(clock.x, mid - 16.0, clock.w, 16.0);
                p.text(t, &self.look.time, fonts.ui_bold, pal.text, Align::Center);
                let d = Rect::new(clock.x, mid, clock.w, 14.0);
                p.text(d, date, fonts.small, pal.text_dim, Align::Center);
            }
            _ => p.text(
                clock,
                &self.look.time,
                fonts.ui_bold,
                pal.text,
                Align::Center,
            ),
        }
        let tray_icons = ["network-wireless", "audio-volume-high", "battery-good"];
        let side = 16.0;
        let mut tx = clock.x - 4.0 - tray_icons.len() as f32 * (side + 6.0);
        for icon in tray_icons {
            let ir = Rect::new(tx, bar.y + ((bar.h - side) / 2.0).round(), side, side);
            p.icon(ir, icon, 1.0);
            tx += side + 6.0;
        }
        p.etched_v(clock.x - 2.0, bar.y + pad, inner_h);
        p.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(top: bool, height: u32) -> Look {
        Look {
            top,
            height,
            time: "12:00".into(),
            date: None,
        }
    }

    #[test]
    fn the_panel_sits_at_its_edge_with_its_height() {
        let area = Rect::new(0.0, 0.0, 400.0, 150.0);
        assert_eq!(
            panel_rect(area, &look(true, 36)),
            Rect::new(0.0, 0.0, 400.0, 36.0)
        );
        assert_eq!(
            panel_rect(area, &look(false, 48)),
            Rect::new(0.0, 102.0, 400.0, 48.0)
        );
        // Never taller than the cut-out leaves room for.
        assert_eq!(panel_rect(area, &look(false, 400)).h, 134.0);
    }
}

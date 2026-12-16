// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The load of the machine in the status bar: rows of lights that go on
//! from left to right.

use pinkstar_i18n::tr;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::{Align, Painter};
use pinkstar_kit::widget::PaintCx;
use pinkstar_kit::{Cx, Widget};

const LIGHTS: usize = 12;
const LIGHT: Size = Size::new(5., 11.);
const SPACE: f32 = 2.;
/// Lights where there is little room.
const FEW: usize = 5;
const GAP: f32 = 6.;
const VALUE: f32 = 38.;
/// What the text beside the lights should keep.
const ROOM: f32 = 150.;

/// What the whole machine does, in percent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub cpu: f32,
    pub memory: f32,
}

#[derive(Debug, Default)]
pub struct Gauges {
    summary: Summary,
    /// Widths of the two names after the last layout.
    names: [f32; 2],
    lights: usize,
}

fn strip(lights: usize) -> f32 {
    lights as f32 * (LIGHT.w + SPACE)
}

fn lit(percent: f32, lights: usize) -> usize {
    let n = (percent.clamp(0., 100.) / 100. * lights as f32).round() as usize;
    // Anything at all shows a light.
    n.max(usize::from(percent >= 0.5))
}

impl Gauges {
    pub fn show(&mut self, cx: &mut Cx<'_>, summary: Summary) {
        if self.summary != summary {
            self.summary = summary;
            cx.request_paint();
        }
    }

    fn rows(&self) -> [(&'static str, f32); 2] {
        [
            ("CPU", self.summary.cpu),
            (tr("Speicher"), self.summary.memory),
        ]
    }
}

impl Widget for Gauges {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let small = cx.theme().fonts.small;
        for (i, (name, _)) in self.rows().into_iter().enumerate() {
            self.names[i] = cx.text_width(name, small).ceil();
        }
        let names = self.names.iter().sum::<f32>();
        let width = |lights| names + 2. * (GAP + strip(lights) + GAP + VALUE) + GAP;
        self.lights = if width(LIGHTS) + ROOM > avail.w {
            FEW
        } else {
            LIGHTS
        };
        let w = width(self.lights);
        Size::new(w.min(avail.w), cx.theme().metrics.row_height)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, small) = (&theme.palette, theme.fonts.small);
        let r = cx.rect;
        let mut x = r.x;
        for ((name, value), width) in self.rows().into_iter().zip(self.names) {
            let label = Rect::new(x, r.y, width + 1., r.h);
            p.text(label, name, small, pal.text_dim, Align::Start);
            x += width + GAP;
            let on = lit(value, self.lights);
            for i in 0..self.lights {
                let top = r.y + ((r.h - LIGHT.h) / 2.).round();
                let at = Rect::new(x + i as f32 * (LIGHT.w + SPACE), top, LIGHT.w, LIGHT.h);
                let stops = if i < on {
                    [(0., pal.pink_light), (1., pal.pink)]
                } else {
                    [(0., pal.field), (1., pal.raised_bottom)]
                };
                p.fill_gradient(at, &stops);
            }
            x += strip(self.lights) + GAP;
            let text = format!("{value:.0} %");
            let place = Rect::new(x, r.y, VALUE, r.h);
            p.text(place, &text, small, pal.text, Align::Start);
            x += VALUE + GAP;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lights_follow_the_load() {
        assert_eq!(lit(0., LIGHTS), 0);
        assert_eq!(lit(1., FEW), 1);
        assert_eq!(lit(50., LIGHTS), LIGHTS / 2);
        assert_eq!(lit(250., FEW), FEW);
    }
}

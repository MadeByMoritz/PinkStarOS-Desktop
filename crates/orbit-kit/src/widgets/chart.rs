// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Running charts: lines with a soft area below them over a grid, for CPU,
//! memory and network curves.

use std::collections::VecDeque;

use tiny_skia::PathBuilder;

use crate::app::Cx;
use crate::geom::{Rect, Size};
use crate::painter::{Align, Fill, Painter};
use crate::theme::Rgba;
use crate::widget::{PaintCx, Widget};

/// Room between the well edge and the plot.
const PAD: f32 = 1.0;
/// Horizontal grid lines, the frame edges not counted.
const GRID_ROWS: usize = 3;
/// A vertical grid line every this many samples.
const GRID_SAMPLES: usize = 10;
const PREFERRED: Size = Size::new(240.0, 96.0);

/// How the vertical axis is scaled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChartRange {
    /// Always this range, like 0 to 100 %.
    Fixed(f32, f32),
    /// From 0 to the largest shown value rounded up to 1, 2 or 5 times a
    /// power of ten, at least the given value.
    Auto(f32),
}

/// One curve of a [`Chart`].
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub label: String,
    pub color: Rgba,
    /// Fill the area below the line.
    pub area: bool,
    values: VecDeque<f32>,
}

/// Round `v` up to 1, 2 or 5 times a power of ten.
pub fn nice_ceiling(v: f32) -> f32 {
    if v <= 0.0 || !v.is_finite() {
        return 1.0;
    }
    let p = 10f32.powf(v.log10().floor());
    for f in [1.0, 2.0, 5.0, 10.0] {
        if f * p >= v * 0.999_9 {
            return f * p;
        }
    }
    10.0 * p
}

/// A chart of the last `capacity` samples of one or more series, newest
/// on the right. New samples repaint only the chart; nothing animates.
pub struct Chart {
    capacity: usize,
    series: Vec<Series>,
    range: ChartRange,
    caption: String,
    /// Formats the top of the vertical axis for its label.
    unit: Box<dyn Fn(f32) -> String>,
    /// Samples pushed in total, so grid lines move with the data.
    pushed: u64,
}

impl Chart {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(2),
            series: Vec::new(),
            range: ChartRange::Fixed(0.0, 100.0),
            caption: String::new(),
            unit: Box::new(|v| format!("{v:.0}")),
            pushed: 0,
        }
    }

    pub fn series(mut self, label: &str, color: Rgba) -> Self {
        self.series.push(Series {
            label: label.to_owned(),
            color,
            area: true,
            values: VecDeque::new(),
        });
        self
    }

    /// A series drawn as a line only.
    pub fn line_series(mut self, label: &str, color: Rgba) -> Self {
        self = self.series(label, color);
        if let Some(s) = self.series.last_mut() {
            s.area = false;
        }
        self
    }

    pub fn range(mut self, range: ChartRange) -> Self {
        self.range = range;
        self
    }

    /// How the axis label shows the top value, like `|v| format!("{v} %")`.
    pub fn unit(mut self, f: impl Fn(f32) -> String + 'static) -> Self {
        self.unit = Box::new(f);
        self
    }

    pub fn set_caption(&mut self, cx: &mut Cx<'_>, caption: &str) {
        if self.caption != caption {
            self.caption = caption.to_owned();
            cx.request_paint();
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Change how many samples are shown; older ones are dropped.
    pub fn set_capacity(&mut self, cx: &mut Cx<'_>, capacity: usize) {
        self.capacity = capacity.max(2);
        for s in &mut self.series {
            while s.values.len() > self.capacity {
                s.values.pop_front();
            }
        }
        cx.request_paint();
    }

    /// One new sample per series, in the order they were added; missing
    /// values repeat the last one.
    pub fn push(&mut self, cx: &mut Cx<'_>, values: &[f32]) {
        self.push_values(values);
        cx.request_paint();
    }

    fn push_values(&mut self, values: &[f32]) {
        for (i, s) in self.series.iter_mut().enumerate() {
            let v = values
                .get(i)
                .copied()
                .filter(|v| v.is_finite())
                .or_else(|| s.values.back().copied())
                .unwrap_or(0.0);
            s.values.push_back(v);
            while s.values.len() > self.capacity {
                s.values.pop_front();
            }
        }
        self.pushed += 1;
    }

    pub fn clear(&mut self, cx: &mut Cx<'_>) {
        for s in &mut self.series {
            s.values.clear();
        }
        cx.request_paint();
    }

    /// Values of a series, oldest first.
    pub fn values(&self, series: usize) -> Vec<f32> {
        self.series
            .get(series)
            .map(|s| s.values.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The vertical range the current data is drawn in.
    pub fn bounds(&self) -> (f32, f32) {
        match self.range {
            ChartRange::Fixed(lo, hi) if hi > lo => (lo, hi),
            ChartRange::Fixed(lo, _) => (lo, lo + 1.0),
            ChartRange::Auto(min_top) => {
                let top = self
                    .series
                    .iter()
                    .flat_map(|s| s.values.iter().copied())
                    .fold(min_top, f32::max);
                (0.0, nice_ceiling(top))
            }
        }
    }
}

impl Widget for Chart {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(PREFERRED.w.min(avail.w), PREFERRED.h.min(avail.h))
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.draw(p, cx, true);
    }
}

impl Chart {
    /// The curves alone, for a preview the size of a thumbnail.
    pub fn paint_small(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.draw(p, cx, false);
    }

    fn draw(&mut self, p: &mut Painter<'_>, cx: &PaintCx, labels: bool) {
        let theme = p.theme();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        let r = cx.rect;
        p.sunken(r, m.radius, pal.field);
        let plot = r.inflate(-PAD - 1.0);
        let grid = pal.white.with_alpha(16);
        for k in 1..=GRID_ROWS {
            let y = (plot.y + plot.h * k as f32 / (GRID_ROWS + 1) as f32).round();
            p.fill_rect(Rect::new(plot.x, y, plot.w, 1.0), grid);
        }
        let step = plot.w / (self.capacity - 1) as f32;
        // Vertical lines sit on fixed samples and scroll with the data.
        let phase = (self.pushed % GRID_SAMPLES as u64) as usize;
        let mut i = GRID_SAMPLES - phase;
        while i < self.capacity {
            let x = (plot.right() - i as f32 * step).round();
            if x > plot.x {
                p.fill_rect(Rect::new(x, plot.y, 1.0, plot.h), grid);
            }
            i += GRID_SAMPLES;
        }
        let (lo, hi) = self.bounds();
        let y_of = |v: f32| plot.bottom() - ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * plot.h;
        p.push_clip(plot);
        for s in &self.series {
            let n = s.values.len();
            if n < 2 {
                continue;
            }
            let x0 = plot.right() - (n - 1) as f32 * step;
            let mut line = PathBuilder::new();
            for (k, &v) in s.values.iter().enumerate() {
                let (x, y) = (x0 + k as f32 * step, y_of(v));
                if k == 0 {
                    line.move_to(x, y);
                } else {
                    line.line_to(x, y);
                }
            }
            if s.area && !cx.disabled {
                let mut area = line.clone();
                area.line_to(plot.right(), plot.bottom());
                area.line_to(x0, plot.bottom());
                area.close();
                if let Some(path) = area.finish() {
                    p.fill_path(
                        &path,
                        Fill::Vertical(&[
                            (0.0, s.color.with_alpha(110)),
                            (1.0, s.color.with_alpha(12)),
                        ]),
                    );
                }
            }
            if let Some(path) = line.finish() {
                let color = if cx.disabled {
                    pal.text_disabled
                } else {
                    s.color
                };
                p.stroke_path(&path, 1.5, color);
            }
        }
        p.pop_clip();
        if !labels {
            return;
        }
        let label = Rect::new(
            plot.x + 6.0,
            plot.y + 2.0,
            plot.w - 12.0,
            fonts.small.line_height(),
        );
        p.text(
            label,
            &(self.unit)(hi),
            fonts.small,
            pal.text_dim,
            Align::End,
        );
        if !self.caption.is_empty() {
            p.text_shadowed(
                label,
                &self.caption,
                fonts.small,
                pal.text,
                Some(pal.ink),
                Align::Start,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_ceilings() {
        assert_eq!(nice_ceiling(0.0), 1.0);
        assert_eq!(nice_ceiling(3.2), 5.0);
        assert_eq!(nice_ceiling(10.0), 10.0);
        assert_eq!(nice_ceiling(1100.0), 2000.0);
        assert!((nice_ceiling(0.07) - 0.1).abs() < 1e-6);
    }

    #[test]
    fn samples_scroll_and_scale() {
        let mut c = Chart::new(3)
            .series("Senden", Rgba::rgb(255, 0, 0))
            .series("Empfangen", Rgba::rgb(0, 255, 0))
            .range(ChartRange::Auto(1.0));
        c.push_values(&[1.0, 2.0]);
        c.push_values(&[3.0]);
        c.push_values(&[4.0, f32::NAN]);
        c.push_values(&[5.0, 7.0]);
        assert_eq!(c.values(0), [3.0, 4.0, 5.0]);
        // Missing and broken values repeat the last good one.
        assert_eq!(c.values(1), [2.0, 2.0, 7.0]);
        assert_eq!(c.bounds(), (0.0, 10.0));
    }

    #[test]
    fn paints_without_data_and_with_data() {
        let chart = Chart::new(30).series("CPU", Rgba::rgb(255, 61, 129));
        let (mut app, id) = crate::widgets::testkit::app_with(chart, Size::new(200.0, 80.0));
        app.render();
        app.with_widget::<Chart, _>(id, |c, cx| {
            for i in 0..40 {
                c.push(cx, &[(i * 7 % 100) as f32]);
            }
        });
        assert!(!app.render().is_empty());
    }
}

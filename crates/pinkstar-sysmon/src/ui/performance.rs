// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The performance page: a card per device on the left, its curves and
//! numbers on the right.

use pinkstar_i18n::tr;
use pinkstar_kit::{
    event::{Keysym, MouseButton},
    geom::{Rect, Size},
    painter::{Align, Fill, Painter},
    widget::{PaintCx, Response},
    widgets::{Chart, ChartRange, Scroller},
    Cx, Widget, WidgetEvent,
};
use std::{collections::HashMap, time::Instant};

use super::readings::{Plot, Reading, Unit};

/// Samples a curve shows.
const SAMPLES: usize = 60;
const CARD: f32 = 64.;
const CARDS: f32 = 244.;
/// Cards of a narrow page: only title and curve.
const CARDS_SLIM: f32 = 108.;
const NARROW: f32 = 600.;
const PICTURE: f32 = 72.;
const HEAD: f32 = 34.;
const LINE: f32 = 18.;
const CHART_LEAST: f32 = 110.;
const BAR: f32 = 26.;
const FACT: f32 = 22.;
const GAP: f32 = 12.;
/// Title of a frame and the room inside it.
const TITLE: f32 = 22.;
const INNER: f32 = 8.;

fn chart(cx: &Cx<'_>, plot: &Plot) -> Chart {
    let pal = &cx.theme().palette;
    let unit = plot.unit;
    let chart = Chart::new(SAMPLES)
        .series("", pal.pink_light)
        .unit(move |v| unit.label(v));
    match unit {
        Unit::Percent => chart,
        Unit::Speed => chart
            .line_series("", pal.text)
            .range(ChartRange::Auto(1000.)),
        Unit::Temperature => chart.range(ChartRange::Fixed(0., 110.)),
    }
}

struct Device {
    data: Reading,
    charts: Vec<Chart>,
}

#[derive(Default)]
pub struct Performance {
    /// Milliseconds between two samples; 0 stands for the usual second.
    pace: u64,
    devices: Vec<Device>,
    cores: Vec<Chart>,
    per_core: bool,
    selected: usize,
    hover: Option<usize>,
    cards: Scroller,
    body: Scroller,
}

/// Heights of the parts of the right side.
struct Plan {
    chart: f32,
    /// The facts stand beside the numbers.
    beside: bool,
    total: f32,
}

fn group_height(lines: usize) -> f32 {
    TITLE + 2. * INNER + lines as f32 * FACT
}

fn plan(data: &Reading, area: Size) -> Plan {
    let beside = area.w >= 520. && !data.facts.is_empty();
    let numbers = group_height(data.numbers.len());
    let facts = if data.facts.is_empty() {
        0.
    } else {
        group_height(data.facts.len())
    };
    let below = if beside {
        numbers.max(facts)
    } else if facts > 0. {
        numbers + GAP + facts
    } else {
        numbers
    };
    let parts = if data.parts.is_empty() {
        0.
    } else {
        LINE + BAR + GAP
    };
    let count = data.plots.len().max(1) as f32;
    let fixed = HEAD + count * (2. * LINE + GAP) + parts + below;
    let chart = ((area.h - fixed) / count).floor().max(CHART_LEAST);
    Plan {
        chart,
        beside,
        total: fixed + count * chart,
    }
}

/// A titled frame with a name and a value per line.
fn paint_group(p: &mut Painter<'_>, r: Rect, title: &str, pairs: &[(String, String)]) {
    let theme = p.theme().clone();
    let (pal, m, f) = (&theme.palette, &theme.metrics, &theme.fonts);
    let head = Rect::new(r.x, r.y, r.w, TITLE);
    p.text(head, title, f.ui_bold, pal.text, Align::Start);
    let frame = Rect::new(r.x, r.y + TITLE, r.w, r.h - TITLE);
    p.round_rect(frame, m.radius, Fill::Solid(pal.ink.with_alpha(48)));
    p.etched_frame(frame, m.radius);
    let inner = frame.inflate(-INNER);
    let name_w = (inner.w * 0.5).min(180.);
    for (i, (name, value)) in pairs.iter().enumerate() {
        let y = inner.y + i as f32 * FACT;
        let left = Rect::new(inner.x, y, name_w - 6., FACT);
        p.text(left, name, f.ui, pal.text_dim, Align::Start);
        let right = Rect::new(inner.x + name_w, y, inner.w - name_w, FACT);
        p.text(right, value, f.ui, pal.text, Align::Start);
    }
}

impl Performance {
    pub fn update(&mut self, cx: &mut Cx<'_>, rows: Vec<Reading>, cores: &[f32]) {
        let selected = self.devices.get(self.selected).map(|d| d.data.id.clone());
        let mut old: HashMap<_, _> = self
            .devices
            .drain(..)
            .map(|d| (d.data.id.clone(), d.charts))
            .collect();
        self.devices = rows
            .into_iter()
            .map(|data| {
                let mut charts = old
                    .remove(&data.id)
                    .filter(|c| c.len() == data.plots.len())
                    .unwrap_or_else(|| data.plots.iter().map(|p| chart(cx, p)).collect());
                for (chart, plot) in charts.iter_mut().zip(&data.plots) {
                    chart.push(cx, &plot.values);
                }
                Device { data, charts }
            })
            .collect();
        self.selected = self
            .devices
            .iter()
            .position(|d| Some(&d.data.id) == selected.as_ref())
            .unwrap_or_default();
        self.cores.resize_with(cores.len(), || {
            Chart::new(SAMPLES)
                .series("", cx.theme().palette.pink_light)
                .unit(|_| String::new())
        });
        for (i, (chart, cpu)) in self.cores.iter_mut().zip(cores).enumerate() {
            chart.push(cx, &[*cpu]);
            chart.set_caption(cx, &format!("{i} · {cpu:.0} %"));
        }
        cx.request_layout();
        cx.request_paint();
    }

    /// Other paces stretch the time the curves cover: they start anew.
    pub fn set_pace(&mut self, cx: &mut Cx<'_>, pace: u64) {
        if pace > 0 && pace != self.pace {
            self.pace = pace;
            let charts = self.devices.iter_mut().flat_map(|d| &mut d.charts);
            for c in charts.chain(&mut self.cores) {
                c.clear(cx);
            }
            cx.request_paint();
        }
    }

    /// Curves of every core instead of one for all.
    pub fn set_per_core(&mut self, cx: &mut Cx<'_>, on: bool) {
        self.per_core = on;
        self.select(cx, 0);
    }

    fn select(&mut self, cx: &mut Cx<'_>, i: usize) {
        self.selected = i.min(self.devices.len().saturating_sub(1));
        let card = Rect::new(0., CARD * self.selected as f32, 1., CARD);
        self.cards.ensure_visible(cx, card, false);
        cx.request_layout();
        cx.request_paint();
    }

    fn card_at(&self, cx: &Cx<'_>, pos: pinkstar_kit::geom::Point) -> Option<usize> {
        let view = self.cards.view();
        let i = (pos.y - view.y + self.cards.offset(cx.now()).y) / CARD;
        (view.contains(pos) && (i as usize) < self.devices.len()).then_some(i as usize)
    }

    fn paint_cards(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m, f) = (&theme.palette, &theme.metrics, &theme.fonts);
        let view = self.cards.view();
        let slim = view.w < CARDS_SLIM + 1.;
        let off = self.cards.offset(cx.now).y;
        p.sunken(view.inflate(1.), m.radius, pal.field);
        p.push_clip(view);
        for (i, d) in self.devices.iter_mut().enumerate() {
            let r = Rect::new(view.x, view.y + i as f32 * CARD - off, view.w, CARD).inflate(-2.);
            if r.bottom() < view.y || r.y > view.bottom() {
                continue;
            }
            let selected = i == self.selected;
            let look = theme.row_selection(cx.focused, cx.window_active);
            let (text, dim) = if selected {
                p.row_selection(r, m.radius, &look, false, false);
                (look.text, look.text.with_alpha(200))
            } else {
                if self.hover == Some(i) {
                    p.round_rect(r, m.radius, Fill::Solid(pal.hover));
                }
                (pal.text, pal.text_dim)
            };
            let inner = r.inflate(-6.);
            let title = &d.data.title;
            let Some(chart) = d.charts.first_mut() else {
                continue;
            };
            if slim {
                let top = Rect::new(inner.x + 2., inner.y - 2., inner.w - 2., 16.);
                p.text(top, title, f.small, text, Align::Start);
                let rect = Rect::new(inner.x + 2., inner.y + 16., inner.w - 2., inner.h - 16.);
                chart.paint_small(p, &PaintCx { rect, ..*cx });
            } else {
                let rect = Rect::new(inner.x + 2., inner.y, PICTURE, inner.h);
                chart.paint_small(p, &PaintCx { rect, ..*cx });
                let x = rect.right() + 10.;
                let w = inner.right() - x;
                let half = inner.h / 2.;
                p.text(
                    Rect::new(x, inner.y + 2., w, half),
                    title,
                    f.ui_bold,
                    text,
                    Align::Start,
                );
                p.text(
                    Rect::new(x, inner.y + half, w, half - 2.),
                    &d.data.now,
                    f.small,
                    dim,
                    Align::Start,
                );
            }
        }
        p.pop_clip();
        self.cards.paint(p, cx.now, cx.disabled);
    }

    fn paint_cores(&mut self, p: &mut Painter<'_>, cx: &PaintCx, plot: Rect) {
        let cols = (self.cores.len() as f32 * plot.w / plot.h / 1.6)
            .sqrt()
            .ceil()
            .max(1.) as usize;
        let rows = self.cores.len().div_ceil(cols).max(1);
        let (w, h) = (plot.w / cols as f32, plot.h / rows as f32);
        for (i, c) in self.cores.iter_mut().enumerate() {
            let rect = Rect::new(
                plot.x + (i % cols) as f32 * w,
                plot.y + (i / cols) as f32 * h,
                w,
                h,
            )
            .inflate(-2.);
            if rect.w > 8. && rect.h > 8. {
                c.paint(p, &PaintCx { rect, ..*cx });
            }
        }
    }

    fn paint_device(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let view = self.body.view();
        let per_core = self.per_core && self.selected == 0 && !self.cores.is_empty();
        let Some(device) = self.devices.get(self.selected) else {
            return;
        };
        let data = device.data.clone();
        let plan = plan(&data, view.size());
        let theme = p.theme().clone();
        let (pal, f) = (&theme.palette, &theme.fonts);
        let seconds = SAMPLES as u64 * if self.pace == 0 { 1000 } else { self.pace } / 1000;
        let span = tr!("{n} Sekunden", n = seconds);
        let (x, w) = (view.x, view.w);
        let mut y = view.y - self.body.offset(cx.now).y;
        p.push_clip(view);
        let head = Rect::new(x, y, w, HEAD);
        let title_w = p.measure(&data.title, f.heading) + 16.;
        p.text(head, &data.title, f.heading, pal.text, Align::Start);
        p.text(
            Rect::new(x + title_w, y, (w - title_w).max(0.), HEAD),
            &data.model,
            f.ui,
            pal.text_dim,
            Align::End,
        );
        y += HEAD;
        for (i, plot) in data.plots.iter().enumerate() {
            let label = Rect::new(x, y, w, LINE);
            p.text(label, &plot.label, f.small, pal.text_dim, Align::Start);
            y += LINE;
            let rect = Rect::new(x, y, w, plan.chart);
            if per_core {
                self.paint_cores(p, cx, rect);
            } else if let Some(c) = self
                .devices
                .get_mut(self.selected)
                .and_then(|d| d.charts.get_mut(i))
            {
                c.paint(p, &PaintCx { rect, ..*cx });
            }
            y += plan.chart;
            let foot = Rect::new(x, y, w, LINE);
            p.text(foot, &span, f.small, pal.text_dim, Align::Start);
            p.text(foot, tr("Jetzt"), f.small, pal.text_dim, Align::End);
            y += LINE + GAP;
        }
        if !data.parts.is_empty() {
            let mut left = x;
            let mut name_x = x;
            let colors = [pal.pink, pal.pink_dark, pal.field];
            for ((share, name), color) in data.parts.iter().zip(colors) {
                let width = share * w;
                p.fill_rect(Rect::new(left, y, width, BAR), color);
                left += width;
                let dot = Rect::new(name_x, y + BAR + 5., 8., 8.);
                p.fill_rect(dot, color);
                p.outline(dot, 0., pal.outline);
                let nw = p.measure(name, f.small);
                let at = Rect::new(dot.right() + 5., y + BAR, nw + 2., LINE);
                p.text(at, name, f.small, pal.text_dim, Align::Start);
                name_x = at.right() + 14.;
            }
            p.outline(Rect::new(x, y, w, BAR), 0., pal.outline);
            y += BAR + LINE + GAP;
        }
        let half = if plan.beside { (w - GAP) / 2. } else { w };
        let numbers = Rect::new(x, y, half, group_height(data.numbers.len()));
        paint_group(p, numbers, tr("Messwerte"), &data.numbers);
        if !data.facts.is_empty() {
            let (fx, fy) = if plan.beside {
                (x + half + GAP, y)
            } else {
                (x, numbers.bottom() + GAP)
            };
            let facts = Rect::new(fx, fy, half, group_height(data.facts.len()));
            paint_group(p, facts, tr("Eigenschaften"), &data.facts);
        }
        p.pop_clip();
        self.body.paint(p, cx.now, cx.disabled);
    }
}

impl Widget for Performance {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&mut self, _: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(avail.w.min(700.), avail.h.min(480.))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, r: Rect) {
        let w = if r.w < NARROW { CARDS_SLIM } else { CARDS };
        let list = Size::new(0., self.devices.len() as f32 * CARD);
        self.cards
            .set_geometry(cx, Rect::new(r.x, r.y, w, r.h).inflate(-1.), list);
        let x = r.x + w + GAP;
        let area = Rect::new(x, r.y, (r.right() - x).max(0.), r.h);
        let total = self
            .devices
            .get(self.selected)
            .map_or(0., |d| plan(&d.data, area.size()).total);
        self.body.set_geometry(cx, area, Size::new(0., total));
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        for s in [&mut self.cards, &mut self.body] {
            // The wheel belongs to the side the pointer is over.
            let here = cx.pointer().is_none_or(|at| s.view().contains(at));
            if here || s.running(cx.now()) {
                if let Some(response) = s.event(cx, &event) {
                    return response;
                }
            }
        }
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hover = self.card_at(cx, pos);
                if hover != self.hover {
                    self.hover = hover;
                    cx.request_paint();
                }
            }
            WidgetEvent::PointerLeave => {
                if self.hover.take().is_some() {
                    cx.request_paint();
                }
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(i) = self.card_at(cx, pos) {
                    self.select(cx, i);
                }
            }
            WidgetEvent::Key(k) if k.pressed => match k.keysym {
                Keysym::UP => self.select(cx, self.selected.saturating_sub(1)),
                Keysym::DOWN => self.select(cx, self.selected + 1),
                _ => return Response::Ignored,
            },
            _ => return Response::Ignored,
        }
        Response::Handled
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let cards = self.cards.animate(cx, now);
        self.body.animate(cx, now) || cards
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.paint_cards(p, cx);
        self.paint_device(p, cx);
        if cx.focused && cx.focus_visible {
            let radius = p.theme().metrics.radius;
            p.focus_ring(self.cards.view(), radius);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_page_scrolls_instead_of_squeezing() {
        let pair = || ("a".to_owned(), "b".to_owned());
        let data = Reading {
            id: String::new(),
            title: String::new(),
            now: String::new(),
            model: String::new(),
            plots: vec![Plot {
                label: String::new(),
                unit: Unit::Percent,
                values: [0.; 2],
            }],
            numbers: vec![pair(), pair(), pair(), pair()],
            facts: vec![pair(), pair()],
            parts: vec![],
        };
        let large = plan(&data, Size::new(700., 600.));
        assert!(large.beside && large.total <= 600.);
        let small = plan(&data, Size::new(160., 200.));
        assert!(!small.beside);
        assert_eq!(small.chart, CHART_LEAST);
        assert!(small.total > 200.);
    }
}

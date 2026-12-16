// SPDX-License-Identifier: LicenseRef-MOL-1.0
use super::model::{bytes, decimal};
use pinkstar_i18n::tr;
use pinkstar_kit::{
    event::{Keysym, MouseButton},
    geom::{Rect, Size},
    painter::{Align, Painter},
    theme::{PlasticKind, VisualState},
    widget::{PaintCx, Response},
    widgets::{Chart, ChartRange, Scroller},
    Cx, Widget, WidgetEvent,
};
use pinkstar_sysmon::{History, SensorKind, Snapshot};
use std::{collections::HashMap, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Percent,
    Speed,
    Temperature,
    Fan,
}
impl Unit {
    fn label(self, n: f32) -> String {
        match self {
            Self::Percent => format!("{} %", decimal(n.into())),
            Self::Speed => format!("{}/s", bytes(n.into())),
            Self::Temperature => format!("{} °C", decimal(n.into())),
            Self::Fan => format!("{n:.0} {}", tr("U/min")),
        }
    }
}
pub(super) struct Reading {
    id: String,
    title: String,
    unit: Unit,
    values: [f32; 2],
    details: Vec<String>,
    bar: Option<[f32; 3]>,
}
pub(super) fn readings(s: &Snapshot) -> Vec<Reading> {
    let count = s.core_mhz.iter().flatten().count();
    let mut cpu = format!("{} {}", tr("Prozesse"), s.processes.len());
    if count > 0 {
        let mhz = s
            .core_mhz
            .iter()
            .flatten()
            .map(|n| u64::from(*n))
            .sum::<u64>()
            / count as u64;
        cpu += &format!("    {mhz} MHz")
    }
    let t = s.uptime.as_secs();
    let mut rows = vec![Reading {
        id: "cpu".into(),
        title: "CPU".into(),
        unit: Unit::Percent,
        values: [s.cpu.total, 0.],
        details: vec![
            format!("{cpu}    {} {}", tr("Threads"), s.load.tasks),
            format!(
                "{}  {:02}:{:02}:{:02}    {}  {} / {} / {}",
                tr("Laufzeit"),
                t / 3600,
                t / 60 % 60,
                t % 60,
                tr("Last"),
                decimal(s.load.one.into()),
                decimal(s.load.five.into()),
                decimal(s.load.fifteen.into())
            ),
        ],
        bar: None,
    }];
    let m = &s.memory;
    if m.total > 0 {
        let total = m.total as f32;
        let free = m.free as f32 / total;
        let cache = (m.cached as f32 / total).min(1. - free);
        rows.push(Reading {
            id: "mem".into(),
            title: tr("Speicher").into(),
            unit: Unit::Percent,
            values: [100. * m.used as f32 / total, 0.],
            details: vec![
                format!(
                    "{} {}    {} {}",
                    tr("Benutzt"),
                    bytes(m.used as f64),
                    tr("Frei"),
                    bytes(m.free as f64)
                ),
                format!(
                    "{} {}    {} {} / {}",
                    tr("Zwischenspeicher"),
                    bytes(m.cached as f64),
                    tr("Auslagerung"),
                    bytes(m.swap_used as f64),
                    bytes(m.swap_total as f64)
                ),
            ],
            bar: Some([(1. - free - cache).max(0.), cache, free]),
        })
    }
    for io in &s.disk_io {
        let mut details = vec![format!(
            "{} {}/s    {} {}/s",
            tr("Lesen"),
            bytes(io.read_per_sec),
            tr("Schreiben"),
            bytes(io.write_per_sec)
        )];
        let mut total = 0;
        let mut used = 0;
        for d in &s.disks {
            let name = d.device.strip_prefix("/dev/").unwrap_or(&d.device);
            if name.strip_prefix(&io.name).is_some_and(|suffix| {
                suffix
                    .trim_start_matches('p')
                    .chars()
                    .all(|c| c.is_ascii_digit())
            }) {
                total += d.total;
                used += d.used;
            }
        }
        if total > 0 {
            details.push(format!(
                "{} {} / {}",
                tr("Belegung"),
                bytes(used as f64),
                bytes(total as f64)
            ))
        }
        details.push(format!(
            "{} {}",
            tr("Last"),
            Unit::Percent.label(io.busy_percent)
        ));
        rows.push(Reading {
            id: format!("disk:{}", io.name),
            title: format!("{} · {}", tr("Datenträger"), io.name),
            unit: Unit::Speed,
            values: [io.read_per_sec as f32, io.write_per_sec as f32],
            details,
            bar: None,
        })
    }
    for n in s.network.iter().filter(|n| !n.loopback) {
        rows.push(Reading {
            id: format!("net:{}", n.name),
            title: format!("{} · {}", tr("Netzwerk"), n.name),
            unit: Unit::Speed,
            values: [n.rx_per_sec as f32, n.tx_per_sec as f32],
            details: vec![
                format!(
                    "{} {}/s    {} {}/s",
                    tr("Empfangen"),
                    bytes(n.rx_per_sec),
                    tr("Senden"),
                    bytes(n.tx_per_sec)
                ),
                format!(
                    "{} {} / {}",
                    tr("Gesamt"),
                    bytes(n.rx_total as f64),
                    bytes(n.tx_total as f64)
                ),
            ],
            bar: None,
        })
    }
    for g in &s.gpus {
        let mut details = vec![];
        if let Some(d) = &g.driver {
            details.push(d.to_string())
        }
        if let (Some(a), Some(b)) = (g.vram_used, g.vram_total) {
            details.push(format!(
                "{} {} / {}",
                tr("Speicher"),
                bytes(a as f64),
                bytes(b as f64)
            ))
        }
        rows.push(Reading {
            id: format!("gpu:{}", g.card),
            title: format!("{} · {}", tr("Grafik"), g.card),
            unit: Unit::Percent,
            values: [g.busy_percent.into(), 0.],
            details,
            bar: None,
        })
    }
    for (i, sensor) in s.sensors.iter().enumerate() {
        let (title, unit, n) = match sensor.kind {
            SensorKind::Temperature { celsius, .. } => {
                (tr("Temperatur"), Unit::Temperature, celsius)
            }
            SensorKind::Fan { rpm } => (tr("Lüfter"), Unit::Fan, rpm as f32),
        };
        rows.push(Reading {
            id: format!("sensor:{i}:{}:{}", sensor.chip, sensor.label),
            title: format!("{title} · {}", sensor.label),
            unit,
            values: [n, 0.],
            details: vec![sensor.chip.to_string()],
            bar: None,
        })
    }
    rows
}

struct Graph {
    data: Reading,
    history: History<[f32; 2]>,
    chart: Chart,
}
impl Graph {
    fn update(old: Option<Self>, data: Reading, cx: &mut Cx<'_>) -> Self {
        let unit = data.unit;
        let mut g = if let Some(mut old) = old {
            old.data = data;
            old
        } else {
            let pal = &cx.theme().palette;
            let mut chart = Chart::new(60)
                .series("", pal.pink_light)
                .unit(move |v| unit.label(v));
            if unit == Unit::Speed {
                chart = chart
                    .line_series("", pal.text)
                    .range(ChartRange::Auto(1000.))
            }
            if unit == Unit::Temperature {
                chart = chart.range(ChartRange::Fixed(-10., 120.))
            }
            if unit == Unit::Fan {
                chart = chart.range(ChartRange::Auto(1000.))
            }
            Self {
                data,
                history: History::new(60),
                chart,
            }
        };
        g.history.push(g.data.values);
        g.chart.push(cx, &g.data.values);
        g
    }
    fn current(&self) -> String {
        let [a, b] = self.history.iter().next_back().unwrap_or_default();
        self.data.unit.label(a + b)
    }
}

#[derive(Default)]
pub struct Performance {
    graphs: Vec<Graph>,
    cores: Vec<Chart>,
    per_core: bool,
    selected: usize,
    scroller: Scroller,
    step: f32,
    toggle: Rect,
}
impl Performance {
    pub fn update(&mut self, cx: &mut Cx<'_>, rows: Vec<Reading>, cores: &[f32]) {
        let selected = self.graphs.get(self.selected).map(|g| g.data.id.clone());
        let mut old: HashMap<_, _> = self
            .graphs
            .drain(..)
            .map(|g| (g.data.id.clone(), g))
            .collect();
        self.graphs = rows
            .into_iter()
            .map(|d| Graph::update(old.remove(&d.id), d, cx))
            .collect();
        self.selected = self
            .graphs
            .iter()
            .position(|g| Some(&g.data.id) == selected.as_ref())
            .unwrap_or_default();
        self.cores.resize_with(cores.len(), || {
            Chart::new(60)
                .series("", cx.theme().palette.pink_light)
                .unit(|_| String::new())
        });
        for (i, (chart, cpu)) in self.cores.iter_mut().zip(cores).enumerate() {
            chart.push(cx, &[*cpu]);
            chart.set_caption(cx, &format!("{} · {:.0} %", i + 1, cpu))
        }
        cx.request_layout();
        cx.request_paint()
    }
    fn select(&mut self, cx: &mut Cx<'_>, i: usize) {
        self.selected = i.min(self.graphs.len().saturating_sub(1));
        self.scroller.ensure_visible(
            cx,
            Rect::new(0., self.step * self.selected as f32, 1., self.step),
            false,
        );
        cx.request_paint()
    }
}
impl Widget for Performance {
    fn focusable(&self) -> bool {
        true
    }
    fn measure(&mut self, _: &mut Cx<'_>, s: Size) -> Size {
        Size::new(0., s.h.min(480.))
    }
    fn layout(&mut self, cx: &mut Cx<'_>, r: Rect) {
        let m = &cx.theme().metrics;
        self.step = m.control_height * 3.;
        let w = (r.w * 0.31).min(m.spacing * 31.);
        self.scroller.set_geometry(
            cx,
            Rect::new(r.x, r.y, w, r.h),
            Size::new(0., self.graphs.len() as f32 * self.step),
        );
    }
    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let Some(response) = self.scroller.event(cx, &event) {
            return response;
        }
        match event {
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let view = self.scroller.view();
                if view.contains(pos) {
                    self.select(
                        cx,
                        ((pos.y - view.y + self.scroller.offset(cx.now()).y) / self.step) as usize,
                    )
                } else if self.selected == 0 && self.toggle.contains(pos) {
                    self.per_core = !self.per_core;
                    cx.request_paint()
                }
            }
            WidgetEvent::Key(k) if k.pressed => match k.keysym {
                Keysym::UP => self.select(cx, self.selected.saturating_sub(1)),
                Keysym::DOWN => self.select(cx, self.selected + 1),
                Keysym::SPACE if self.selected == 0 => {
                    self.per_core = !self.per_core;
                    cx.request_paint()
                }
                _ => return Response::Ignored,
            },
            _ => return Response::Ignored,
        }
        Response::Handled
    }
    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.scroller.animate(cx, now)
    }
    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (m, pal, f) = (&theme.metrics, &theme.palette, &theme.fonts);
        let gap = m.spacing;
        let h = m.control_height;
        let view = self.scroller.view();
        p.push_clip(view);
        for (i, g) in self.graphs.iter_mut().enumerate() {
            let r = Rect::new(
                view.x,
                view.y + i as f32 * self.step - self.scroller.offset(cx.now).y,
                view.w,
                self.step,
            )
            .inflate(-m.spacing_small);
            if r.bottom() < view.y || r.y > view.bottom() {
                continue;
            }
            if i == self.selected {
                p.fill_rect(r, pal.panel);
                p.outline_inset(r, m.radius, 1, pal.pink)
            }
            let inner = r.inflate(-m.spacing_small);
            p.text(
                Rect::new(inner.x, inner.y, inner.w, h),
                &g.data.title,
                f.ui_bold,
                pal.text,
                Align::Start,
            );
            let plot = Rect::new(inner.x, inner.y + h, inner.w, inner.h - h);
            g.chart.paint(p, &PaintCx { rect: plot, ..*cx });
        }
        p.pop_clip();
        self.scroller.paint(p, cx.now, cx.disabled);
        let Some(g) = self.graphs.get_mut(self.selected) else {
            return;
        };
        let x = view.right() + gap * 3.;
        let area = Rect::new(x, cx.rect.y, cx.rect.right() - x - gap, cx.rect.h);
        let toggle_w = if self.selected == 0 { gap * 12. } else { 0. };
        self.toggle = Rect::new(area.right() - toggle_w, area.y, toggle_w, h);
        p.text(
            Rect::new(x, area.y, area.w - toggle_w, h),
            &g.data.title,
            f.heading,
            pal.text,
            Align::Start,
        );
        if self.selected == 0 {
            p.plastic(
                self.toggle,
                m.radius,
                &theme.plastic(PlasticKind::Button, VisualState::default()),
            );
            p.text(
                self.toggle,
                if self.per_core {
                    tr("Gesamt")
                } else {
                    tr("Je Kern")
                },
                f.ui,
                pal.text,
                Align::Center,
            )
        }
        let line = Rect::new(x, area.y + h, area.w, h);
        p.text(line, &g.current(), f.mono, pal.pink_light, Align::Start);
        p.text(line, tr("60 Sekunden"), f.small, pal.text_dim, Align::End);
        let plot = Rect::new(x, area.y + 2. * h + gap, area.w, area.h - 7. * h - gap * 2.);
        if self.selected == 0 && self.per_core && !self.cores.is_empty() {
            let cols = (self.cores.len() as f32 * plot.w / plot.h)
                .sqrt()
                .ceil()
                .max(1.) as usize;
            let rows = self.cores.len().div_ceil(cols);
            let w = plot.w / cols as f32;
            let height = plot.h / rows as f32;
            for (i, c) in self.cores.iter_mut().enumerate() {
                let rect = Rect::new(
                    plot.x + (i % cols) as f32 * w,
                    plot.y + (i / cols) as f32 * height,
                    w,
                    height,
                )
                .inflate(-m.spacing_small / 2.);
                if rect.w > m.grid && rect.h > m.grid {
                    c.paint(p, &PaintCx { rect, ..*cx })
                }
            }
        } else {
            g.chart.paint(p, &PaintCx { rect: plot, ..*cx })
        }
        let mut y = plot.bottom() + gap;
        if let Some(parts) = g.data.bar {
            let mut left = x;
            for (ratio, color) in parts
                .into_iter()
                .zip([pal.pink_dark, pal.text_dim, pal.field])
            {
                let width = ratio * area.w;
                p.fill_rect(Rect::new(left, y, width, h / 2.), color);
                left += width;
            }
            y += h;
        }
        for s in &g.data.details {
            let mut font = f.ui;
            font.size *= (area.w / p.measure(s, font).max(1.)).min(1.);
            p.text(Rect::new(x, y, area.w, h), s, font, pal.text, Align::Start);
            y += h;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_devices_and_memory_split() {
        let mut snapshot = Snapshot::default();
        let rows = readings(&snapshot);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "cpu");
        snapshot.memory.total = 100;
        snapshot.memory.free = 25;
        snapshot.memory.cached = 25;
        snapshot.memory.used = 60;
        let rows = readings(&snapshot);
        assert_eq!(rows[1].values, [60., 0.]);
        assert_eq!(rows[1].bar, Some([0.5, 0.25, 0.25]));
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Arranging outputs: logical geometry, fitting them into the preview,
//! snapping a dragged output to its neighbours, the scale steps, and what
//! follows for the others when one changes its mode, goes off or mirrors.

use orbit_i18n::{language, mark, Language};

/// A mode an output offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: i32,
    pub height: i32,
    pub refresh_mhz: i32,
}

/// An output as the compositor reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub name: String,
    /// Human readable model, may be empty.
    pub description: String,
    /// Position in the logical desktop space.
    pub x: i32,
    pub y: i32,
    /// Mode size in device pixels.
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub refresh_mhz: i32,
    /// `MAKE/MODEL/SERIAL`, what the compositor remembers the screen by;
    /// empty when the screen does not tell.
    pub edid: String,
    pub enabled: bool,
    /// Name of the output whose picture this one shows.
    pub mirror: Option<String>,
    /// Degrees it is turned clockwise.
    pub rotation: u16,
    /// The main screen, which has the panel.
    pub primary: bool,
    pub colours: Colours,
    /// Every mode on offer, best first.
    pub modes: Vec<Mode>,
}

/// What a screen does with colours. Takes effect without `Anwenden`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Colours {
    pub hdr_capable: bool,
    pub hdr: bool,
    /// Brightness of white with HDR.
    pub white: u32,
    /// Path of an ICC file, or `edid`.
    pub profile: Option<String>,
}

impl Output {
    /// Part of the desktop: neither off nor the mirror of another output.
    pub fn on_desktop(&self) -> bool {
        self.enabled && self.mirror.is_none()
    }

    pub fn mode(&self) -> Mode {
        Mode {
            width: self.width,
            height: self.height,
            refresh_mhz: self.refresh_mhz,
        }
    }

    /// The sizes on offer without repetition, with the current one.
    pub fn sizes(&self) -> Vec<(i32, i32)> {
        let mut sizes: Vec<(i32, i32)> = Vec::new();
        let current = (self.width, self.height);
        for size in self.modes.iter().map(|m| (m.width, m.height)) {
            if !sizes.contains(&size) {
                sizes.push(size);
            }
        }
        if !sizes.contains(&current) {
            sizes.insert(0, current);
        }
        sizes
    }

    /// The refresh rates on offer at the current size, highest first.
    pub fn rates(&self) -> Vec<i32> {
        let mut rates: Vec<i32> = self
            .modes
            .iter()
            .filter(|m| (m.width, m.height) == (self.width, self.height))
            .map(|m| m.refresh_mhz)
            .chain([self.refresh_mhz])
            .collect();
        rates.sort_unstable_by(|a, b| b.cmp(a));
        rates.dedup();
        rates
    }

    /// Whether the compositor did what `wish` asked for. Where an output
    /// that is not part of the desktop lies does not matter.
    pub fn fulfils(&self, wish: &Output) -> bool {
        self.enabled == wish.enabled
            && self.mirror == wish.mirror
            && (!wish.enabled || self.rotation == wish.rotation)
            && (!wish.enabled || self.mode() == wish.mode())
            && (!wish.on_desktop()
                || ((self.x, self.y) == (wish.x, wish.y) && (self.scale - wish.scale).abs() < 0.01))
    }

    /// Size in logical pixels at the current scale.
    pub fn logical_size(&self) -> (i32, i32) {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (w, h) = if self.rotation.is_multiple_of(180) {
            (self.width, self.height)
        } else {
            (self.height, self.width)
        };
        (
            (f64::from(w) / s).round() as i32,
            (f64::from(h) / s).round() as i32,
        )
    }

    pub fn rect(&self) -> Rect {
        let (w, h) = self.logical_size();
        Rect {
            x: self.x,
            y: self.y,
            w,
            h,
        }
    }

    pub fn resolution_label(&self) -> String {
        format!("{} × {}", self.width, self.height)
    }

    /// The refresh rate in whole hertz, `None` when the compositor did not
    /// say.
    pub fn refresh_label(&self) -> Option<String> {
        (self.refresh_mhz > 0)
            .then(|| format!("{} Hz", (f64::from(self.refresh_mhz) / 1000.0).round()))
    }

    pub fn mode_label(&self) -> String {
        match self.refresh_label() {
            Some(hz) => format!("{}, {hz}", self.resolution_label()),
            None => self.resolution_label(),
        }
    }
}

/// An integer rectangle in logical desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    fn right(self) -> i32 {
        self.x + self.w
    }

    fn bottom(self) -> i32 {
        self.y + self.h
    }

    fn overlaps(self, o: Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    /// Shares an edge or a corner with `o` without overlapping.
    fn touches(self, o: Rect) -> bool {
        let h = self.x <= o.right() && o.x <= self.right();
        let v = self.y <= o.bottom() && o.y <= self.bottom();
        h && v && !self.overlaps(o)
    }
}

/// A refresh rate to choose from: `60 Hz`, `59,94 Hz`. Screens offer rates
/// that only differ after the comma.
pub fn rate_label(refresh_mhz: i32) -> String {
    let text = format!("{:.2}", f64::from(refresh_mhz) / 1000.0);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match language() {
        Language::German => format!("{} Hz", text.replace('.', ",")),
        Language::English => format!("{text} Hz"),
    }
}

/// Ways to turn a screen, under their names.
pub const ROTATIONS: [(u16, &str); 4] = [
    (0, mark("Normal")),
    (90, mark("Nach rechts gedreht (90°)")),
    (180, mark("Auf dem Kopf (180°)")),
    (270, mark("Nach links gedreht (270°)")),
];

/// The scale steps offered: 100 % to 200 % in quarters, then halves, the
/// same the compositor picks from for a new screen.
pub const SCALES: [f64; 8] = [0.9, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

pub fn scale_label(scale: f64) -> String {
    format!("{} %", (scale * 100.0).round())
}

/// The step closest to `scale`.
pub fn scale_index(scale: f64) -> usize {
    SCALES
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - scale).abs().total_cmp(&(b.1 - scale).abs()))
        .map_or(0, |(i, _)| i)
}

/// Maps desktop coordinates into the preview.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub factor: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Fit {
    pub fn to_view(&self, x: i32, y: i32) -> (f32, f32) {
        (
            x as f32 * self.factor + self.dx,
            y as f32 * self.factor + self.dy,
        )
    }

    pub fn to_desktop(&self, vx: f32, vy: f32) -> (i32, i32) {
        let f = if self.factor > 0.0 { self.factor } else { 1.0 };
        (
            ((vx - self.dx) / f).round() as i32,
            ((vy - self.dy) / f).round() as i32,
        )
    }
}

/// Fit the bounding box of `rects` centred into a `w` × `h` view with
/// `margin` on every side. The factor leaves room for dragging an output
/// next to the others.
pub fn fit(rects: &[Rect], w: f32, h: f32, margin: f32) -> Fit {
    let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
        rects.iter().map(|r| r.x).min(),
        rects.iter().map(|r| r.y).min(),
        rects.iter().map(|r| r.right()).max(),
        rects.iter().map(|r| r.bottom()).max(),
    ) else {
        return Fit {
            factor: 1.0,
            dx: 0.0,
            dy: 0.0,
        };
    };
    let bw = (x1 - x0).max(1) as f32;
    let bh = (y1 - y0).max(1) as f32;
    let factor = ((w - 2.0 * margin) / bw)
        .min((h - 2.0 * margin) / bh)
        .max(0.01);
    Fit {
        factor,
        dx: ((w - bw * factor) / 2.0 - x0 as f32 * factor).round(),
        dy: ((h - bh * factor) / 2.0 - y0 as f32 * factor).round(),
    }
}

/// Move rect `index` to `(x, y)`, snapping its edges to the edges of the
/// others when they are closer than `threshold`.
pub fn snap(rects: &[Rect], index: usize, x: i32, y: i32, threshold: i32) -> (i32, i32) {
    let Some(me) = rects.get(index).copied() else {
        return (x, y);
    };
    let others = rects.iter().enumerate().filter(|(i, _)| *i != index);
    let mut best_x: Option<i32> = None;
    let mut best_y: Option<i32> = None;
    for (_, o) in others {
        for cx in [o.x - me.w, o.right(), o.x, o.right() - me.w] {
            let d = (cx - x).abs();
            if d <= threshold && best_x.is_none_or(|b| d < (b - x).abs()) {
                best_x = Some(cx);
            }
        }
        for cy in [o.y - me.h, o.bottom(), o.y, o.bottom() - me.h] {
            let d = (cy - y).abs();
            if d <= threshold && best_y.is_none_or(|b| d < (b - y).abs()) {
                best_y = Some(cy);
            }
        }
    }
    (best_x.unwrap_or(x), best_y.unwrap_or(y))
}

/// Where rect `index` ends up after a drop: pushed out of overlaps and
/// pulled back against the nearest other output, so the desktop has no
/// holes. Returns its new position.
pub fn settle(rects: &[Rect], index: usize) -> (i32, i32) {
    let Some(mut me) = rects.get(index).copied() else {
        return (0, 0);
    };
    let others: Vec<Rect> = rects
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != index)
        .map(|(_, r)| *r)
        .collect();
    if others.is_empty() {
        return (0, 0);
    }
    // Overlaps are resolved by the shortest push; a few rounds cover
    // pushes into a third output.
    for _ in 0..4 {
        let Some(o) = others.iter().find(|o| me.overlaps(**o)) else {
            break;
        };
        let pushes = [
            (o.right() - me.x, 0),
            (o.x - me.right(), 0),
            (0, o.bottom() - me.y),
            (0, o.y - me.bottom()),
        ];
        if let Some((dx, dy)) = pushes
            .into_iter()
            .min_by_key(|(dx, dy)| dx.abs() + dy.abs())
        {
            me.x += dx;
            me.y += dy;
        }
    }
    if others.iter().any(|o| me.touches(*o)) {
        return (me.x, me.y);
    }
    // Not attached: slide next to the closest output.
    let gap = |o: &Rect| {
        let gx = (o.x - me.right()).max(me.x - o.right()).max(0);
        let gy = (o.y - me.bottom()).max(me.y - o.bottom()).max(0);
        gx + gy
    };
    let Some(o) = others.iter().min_by_key(|o| gap(o)).copied() else {
        return (me.x, me.y);
    };
    let (mut x, mut y) = (me.x, me.y);
    if me.x >= o.right() {
        x = o.right();
    } else if me.right() <= o.x {
        x = o.x - me.w;
    }
    if me.y >= o.bottom() {
        y = o.bottom();
    } else if me.bottom() <= o.y {
        y = o.y - me.h;
    }
    // Moved on both axes it would only touch a corner; on the axis with
    // the shorter way it aligns with the nearer edge of the neighbour.
    let nearer = |v: i32, a: i32, b: i32| if (a - v).abs() <= (b - v).abs() { a } else { b };
    if x != me.x && y != me.y {
        if (x - me.x).abs() >= (y - me.y).abs() {
            y = nearer(me.y, o.y, o.bottom() - me.h);
        } else {
            x = nearer(me.x, o.x, o.right() - me.w);
        }
    }
    let candidate = Rect { x, y, ..me };
    if others.iter().any(|r| candidate.overlaps(*r)) {
        return (me.x, me.y);
    }
    (x, y)
}

/// Puts the outputs of the desktop back together after one changed its
/// size or the set changed: `anchor` stays, the others move until they touch
/// without overlapping, and the top left corner becomes 0,0.
fn reflow(outputs: &mut [Output], anchor: usize) {
    let desktop: Vec<usize> = (0..outputs.len())
        .filter(|&i| outputs[i].on_desktop())
        .collect();
    let rects =
        |outputs: &[Output]| -> Vec<Rect> { desktop.iter().map(|&i| outputs[i].rect()).collect() };
    let fixed = if desktop.contains(&anchor) {
        Some(anchor)
    } else {
        desktop.first().copied()
    };
    for (n, &i) in desktop.iter().enumerate() {
        if Some(i) != fixed {
            (outputs[i].x, outputs[i].y) = settle(&rects(outputs), n);
        }
    }
    let placed = rects(outputs);
    let clash = placed
        .iter()
        .enumerate()
        .any(|(n, a)| placed[n + 1..].iter().any(|b| a.overlaps(*b)));
    if clash {
        // Pushing went in circles between three or more: a plain row always
        // works.
        let mut row = desktop.clone();
        row.sort_by_key(|&i| (outputs[i].x, outputs[i].y));
        let mut x = 0;
        for i in row {
            (outputs[i].x, outputs[i].y) = (x, 0);
            x += outputs[i].logical_size().0;
        }
    }
    normalize(outputs);
}

/// Sets the scale of output `index`; its neighbours make room.
pub fn rescale(outputs: &mut [Output], index: usize, scale: f64) {
    if let Some(o) = outputs.get_mut(index) {
        o.scale = scale;
        reflow(outputs, index);
    }
}

/// Turns output `index`; its neighbours make room.
pub fn rotate(outputs: &mut [Output], index: usize, degrees: u16) {
    if let Some(o) = outputs.get_mut(index) {
        o.rotation = degrees;
        reflow(outputs, index);
    }
}

/// Makes output `index` the main one; there is only one.
pub fn set_primary(outputs: &mut [Output], index: usize) {
    for (i, o) in outputs.iter_mut().enumerate() {
        o.primary = i == index;
    }
}

/// Sets the size of output `index` in pixels, at the highest refresh rate
/// it has there.
pub fn resize(outputs: &mut [Output], index: usize, size: (i32, i32)) {
    let Some(o) = outputs.get_mut(index) else {
        return;
    };
    if (o.width, o.height) == size {
        return;
    }
    let Some(best) = o
        .modes
        .iter()
        .filter(|m| (m.width, m.height) == size)
        .map(|m| m.refresh_mhz)
        .max()
    else {
        return;
    };
    (o.width, o.height) = size;
    o.refresh_mhz = best;
    reflow(outputs, index);
}

/// Output `index` joins the desktop: at the right end, where it overlaps
/// nothing.
fn join(outputs: &mut [Output], index: usize) {
    let end = outputs
        .iter()
        .enumerate()
        .filter(|(i, o)| *i != index && o.on_desktop())
        .map(|(_, o)| (o.rect().right(), o.y))
        .max_by_key(|(right, _)| *right);
    if let Some(o) = outputs.get_mut(index) {
        (o.x, o.y) = end.unwrap_or((0, 0));
    }
}

/// Whoever mirrors output `index` becomes part of the desktop, because that
/// output no longer has a picture of its own.
fn release_mirrors(outputs: &mut [Output], index: usize) {
    let Some(name) = outputs.get(index).map(|o| o.name.clone()) else {
        return;
    };
    for i in 0..outputs.len() {
        if outputs[i].mirror.as_ref() == Some(&name) {
            outputs[i].mirror = None;
            join(outputs, i);
        }
    }
}

/// Whether output `index` may be switched off: one has to stay on.
pub fn can_switch_off(outputs: &[Output], index: usize) -> bool {
    outputs
        .iter()
        .enumerate()
        .any(|(i, o)| i != index && o.enabled)
}

pub fn set_enabled(outputs: &mut [Output], index: usize, on: bool) {
    if outputs.get(index).is_none_or(|o| o.enabled == on)
        || (!on && !can_switch_off(outputs, index))
    {
        return;
    }
    outputs[index].enabled = on;
    if on {
        if outputs[index].on_desktop() {
            join(outputs, index);
        }
    } else {
        release_mirrors(outputs, index);
    }
    reflow(outputs, index);
}

/// The outputs whose picture output `index` can show.
pub fn mirror_sources(outputs: &[Output], index: usize) -> Vec<String> {
    outputs
        .iter()
        .enumerate()
        .filter(|(i, o)| *i != index && o.on_desktop())
        .map(|(_, o)| o.name.clone())
        .collect()
}

pub fn set_mirror(outputs: &mut [Output], index: usize, source: Option<String>) {
    if outputs.get(index).is_none_or(|o| o.mirror == source) {
        return;
    }
    if let Some(s) = &source {
        if !mirror_sources(outputs, index).contains(s) {
            return;
        }
    }
    let leaves = source.is_some();
    outputs[index].mirror = source;
    if leaves {
        release_mirrors(outputs, index);
    } else {
        join(outputs, index);
    }
    reflow(outputs, index);
}

/// Shift the desktop so its top left corner is 0,0.
pub fn normalize(outputs: &mut [Output]) {
    let desktop = || outputs.iter().filter(|o| o.on_desktop());
    let (Some(x0), Some(y0)) = (desktop().map(|o| o.x).min(), desktop().map(|o| o.y).min()) else {
        return;
    };
    for o in outputs.iter_mut().filter(|o| o.on_desktop()) {
        o.x -= x0;
        o.y -= y0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    fn output(name: &str, x: i32, w: i32, h: i32, scale: f64) -> Output {
        Output {
            name: name.into(),
            description: String::new(),
            x,
            y: 0,
            width: w,
            height: h,
            scale,
            refresh_mhz: 60_000,
            edid: String::new(),
            enabled: true,
            mirror: None,
            rotation: 0,
            primary: false,
            colours: Default::default(),
            modes: Vec::new(),
        }
    }

    fn mode(width: i32, height: i32, refresh_mhz: i32) -> Mode {
        Mode {
            width,
            height,
            refresh_mhz,
        }
    }

    /// A notebook with a desk screen to its right.
    fn desk() -> Vec<Output> {
        let mut v = vec![
            output("eDP-1", 0, 1920, 1080, 1.0),
            output("DP-1", 1920, 2560, 1440, 1.0),
        ];
        v[1].modes = vec![
            mode(2560, 1440, 144_000),
            mode(2560, 1440, 59_940),
            mode(1920, 1080, 60_000),
            mode(1920, 1080, 120_000),
        ];
        v
    }

    #[test]
    fn modes_are_chosen_by_size_and_rate() {
        let mut v = desk();
        assert_eq!(v[1].sizes(), vec![(2560, 1440), (1920, 1080)]);
        // The current rate is listed even if the screen kept quiet about it.
        assert_eq!(v[1].rates(), vec![144_000, 60_000, 59_940]);
        assert_eq!(v[0].sizes(), vec![(1920, 1080)]);
        resize(&mut v, 1, (1920, 1080));
        assert_eq!(v[1].mode(), mode(1920, 1080, 120_000));
        resize(&mut v, 1, (640, 480));
        assert_eq!(v[1].mode(), mode(1920, 1080, 120_000));
    }

    #[test]
    fn a_smaller_mode_pulls_the_neighbour_back() {
        let mut v = desk();
        v.swap(0, 1);
        (v[0].x, v[1].x) = (0, 2560);
        resize(&mut v, 0, (1920, 1080));
        assert_eq!((v[0].x, v[1].x), (0, 1920));
    }

    #[test]
    fn one_output_stays_on() {
        let mut v = desk();
        set_enabled(&mut v, 0, false);
        assert!(!v[0].enabled);
        assert_eq!((v[1].x, v[1].y), (0, 0));
        assert!(!can_switch_off(&v, 1));
        set_enabled(&mut v, 1, false);
        assert!(v[1].enabled);
        set_enabled(&mut v, 0, true);
        assert!(!v[0].rect().overlaps(v[1].rect()));
        assert_eq!(v[0].x, 2560);
    }

    #[test]
    fn mirrors_leave_the_desktop_and_return() {
        let mut v = desk();
        assert_eq!(mirror_sources(&v, 1), vec!["eDP-1".to_owned()]);
        set_mirror(&mut v, 1, Some("eDP-1".into()));
        assert!(!v[1].on_desktop());
        assert!(mirror_sources(&v, 0).is_empty());
        // The source goes off: its mirror takes over as the desktop.
        let mut off = v.clone();
        set_enabled(&mut off, 0, false);
        assert!(off[1].on_desktop());
        assert_eq!(off[1].x, 0);
        set_mirror(&mut v, 1, None);
        assert_eq!((v[1].x, v[1].y), (1920, 0));
        set_mirror(&mut v, 1, Some("nothing".into()));
        assert_eq!(v[1].mirror, None);
    }

    #[test]
    fn three_outputs_never_overlap() {
        let mut v = vec![
            output("a", 0, 1000, 1000, 1.0),
            output("b", 1000, 1000, 1000, 1.0),
            output("c", 2000, 1000, 1000, 1.0),
        ];
        for (i, scale) in [(1, 0.5), (0, 0.5), (2, 2.0), (1, 1.0)] {
            rescale(&mut v, i, scale);
            for a in 0..3 {
                for b in a + 1..3 {
                    assert!(!v[a].rect().overlaps(v[b].rect()), "{v:?}");
                }
            }
        }
    }

    #[test]
    fn a_wish_is_compared_where_it_matters() {
        let v = desk();
        assert!(v[1].fulfils(&v[1]));
        let moved = Output {
            x: 5,
            ..v[1].clone()
        };
        assert!(!v[1].fulfils(&moved));
        let slower = Output {
            refresh_mhz: 59_940,
            ..v[1].clone()
        };
        assert!(!v[1].fulfils(&slower));
        let off = Output {
            enabled: false,
            ..v[1].clone()
        };
        assert!(off.fulfils(&Output {
            x: 9,
            ..off.clone()
        }));
        assert!(!v[1].fulfils(&off));
    }

    #[test]
    fn rates_show_what_differs() {
        assert_eq!(rate_label(60_000), "60 Hz");
        assert_eq!(rate_label(59_940), "59,94 Hz");
        assert_eq!(rate_label(144_001), "144 Hz");
    }

    #[test]
    fn logical_size_divides_by_scale() {
        let o = output("eDP-1", 0, 2880, 1800, 1.5);
        assert_eq!(o.logical_size(), (1920, 1200));
        assert_eq!(o.mode_label(), "2880 × 1800, 60 Hz");
        let broken = Output { scale: 0.0, ..o };
        assert_eq!(broken.logical_size(), (2880, 1800));
    }

    #[test]
    fn rescaling_keeps_the_outputs_together() {
        let mut v = vec![
            output("eDP-1", 0, 2880, 1800, 2.0),
            output("HDMI-A-1", 1440, 2560, 1440, 1.0),
        ];
        rescale(&mut v, 0, 1.5);
        assert_eq!((v[1].x, v[1].y), (1920, 0));
        rescale(&mut v, 0, 2.0);
        assert_eq!((v[1].x, v[1].y), (1440, 0));
        rescale(&mut v, 7, 1.0);
        assert_eq!(v[0].scale, 2.0);
    }

    #[test]
    fn scale_steps() {
        assert_eq!(scale_index(1.3), 2);
        assert_eq!(scale_index(3.2), 7);
        assert_eq!(scale_label(1.25), "125 %");
    }

    #[test]
    fn fit_centres_the_desktop() {
        let f = fit(
            &[r(0, 0, 1920, 1080), r(1920, 0, 1280, 1024)],
            400.0,
            200.0,
            20.0,
        );
        let (x0, y0) = f.to_view(0, 0);
        let (x1, _) = f.to_view(3200, 0);
        assert!((x0 - (400.0 - (x1 - x0)) / 2.0).abs() <= 1.0);
        assert!(x0 >= 20.0 && y0 >= 20.0);
        assert_eq!(f.to_desktop(x1, y0), (3200, 0));
        assert_eq!(fit(&[], 10.0, 10.0, 1.0).factor, 1.0);
    }

    #[test]
    fn snapping_attracts_edges() {
        let rects = [r(0, 0, 1920, 1080), r(2000, 30, 1280, 1024)];
        assert_eq!(snap(&rects, 1, 1950, 25, 64), (1920, 0));
        assert_eq!(snap(&rects, 1, 2500, 500, 64), (2500, 500));
    }

    #[test]
    fn settle_pushes_out_of_overlaps() {
        let rects = [r(0, 0, 1920, 1080), r(1800, 100, 1280, 1024)];
        assert_eq!(settle(&rects, 1), (1920, 100));
    }

    #[test]
    fn settle_closes_gaps() {
        let rects = [r(0, 0, 1920, 1080), r(2500, 200, 1280, 1024)];
        assert_eq!(settle(&rects, 1), (1920, 200));
        let below = [r(0, 0, 1920, 1080), r(100, 1500, 1280, 1024)];
        assert_eq!(settle(&below, 1), (100, 1080));
        let corner = [r(0, 0, 1920, 1080), r(2500, 1500, 1280, 1024)];
        assert_eq!(settle(&corner, 1), (1920, 56));
    }

    #[test]
    fn single_output_goes_to_the_origin() {
        assert_eq!(settle(&[r(300, 40, 1920, 1080)], 0), (0, 0));
    }

    #[test]
    fn normalize_moves_to_origin() {
        let mut v = vec![
            output("a", -1280, 1280, 1024, 1.0),
            output("b", 0, 1920, 1080, 1.0),
        ];
        normalize(&mut v);
        assert_eq!((v[0].x, v[1].x), (0, 1280));
    }
}

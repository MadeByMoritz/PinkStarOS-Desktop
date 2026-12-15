// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Arranging outputs: logical geometry, fitting them into the preview,
//! snapping a dragged output to its neighbours and the scale steps.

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
}

impl Output {
    /// Size in logical pixels at the current scale.
    pub fn logical_size(&self) -> (i32, i32) {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        (
            (f64::from(self.width) / s).round() as i32,
            (f64::from(self.height) / s).round() as i32,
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

/// The scale steps offered: 100 % to 200 % in quarters.
pub const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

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

/// Sets the scale of output `index` and moves the others until they touch
/// it again without overlapping: a new scale changes its logical size.
pub fn rescale(outputs: &mut [Output], index: usize, scale: f64) {
    let Some(o) = outputs.get_mut(index) else {
        return;
    };
    o.scale = scale;
    for i in (0..outputs.len()).filter(|&i| i != index) {
        let rects: Vec<Rect> = outputs.iter().map(Output::rect).collect();
        let (x, y) = settle(&rects, i);
        if let Some(o) = outputs.get_mut(i) {
            o.x = x;
            o.y = y;
        }
    }
    normalize(outputs);
}

/// Shift all outputs so the top left corner of the desktop is 0,0.
pub fn normalize(outputs: &mut [Output]) {
    let (Some(x0), Some(y0)) = (
        outputs.iter().map(|o| o.x).min(),
        outputs.iter().map(|o| o.y).min(),
    ) else {
        return;
    };
    for o in outputs {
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
        }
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
        assert_eq!(SCALES.len(), 5);
        assert_eq!(scale_index(1.3), 1);
        assert_eq!(scale_index(3.0), 4);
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

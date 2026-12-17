// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Containers that arrange their children: rows and columns ([`Flex`]),
//! forms ([`Grid`]) and flexible gaps ([`Spacer`]).
//!
//! Positions are rounded to whole logical pixels so neighbouring widgets
//! share their edges exactly; with the painter rounding each edge to device
//! pixels on its own there are no seams or overlaps at fractional scales.

use crate::app::Cx;
use crate::geom::{Insets, Rect, Size};
use crate::painter::{Fill, Painter};
use crate::widget::{PaintCx, Widget, WidgetId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Placement of children across the main axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossAlign {
    #[default]
    Stretch,
    Start,
    Center,
    End,
}

/// Where free space goes when no child is flexible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainAlign {
    #[default]
    Start,
    Center,
    End,
}

/// Background a container paints behind its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Surface {
    #[default]
    None,
    /// The window colour, for the root of a window.
    Window,
    /// A raised panel with a bevel (tool panels, tab pages).
    Raised,
    /// A sunken well (around lists without their own frame).
    Sunken,
    /// The bar gradient with a dark line below (tool bars, status bars).
    Chrome,
}

/// Lay out `sizes` (main axis) into `avail` with `spacing`, growing flexible
/// children into free space and shrinking them down to their minimum when
/// there is too little. Returns start and length of every child.
fn distribute(
    sizes: &[f32],
    flex: &[f32],
    mins: &[f32],
    maxs: &[f32],
    avail: f32,
    spacing: f32,
    align: MainAlign,
) -> Vec<(f32, f32)> {
    let n = sizes.len();
    if n == 0 {
        return Vec::new();
    }
    let gaps = spacing * (n.saturating_sub(1)) as f32;
    let total: f32 = sizes.iter().sum::<f32>() + gaps;
    let mut lens = sizes.to_vec();
    let flex_total: f32 = flex.iter().sum();
    let extra = avail - total;
    let mut start = 0.0;
    if extra > 0.0 {
        if flex_total > 0.0 {
            for ((len, f), max) in lens.iter_mut().zip(flex).zip(maxs) {
                if *f > 0.0 {
                    *len = (*len + extra * f / flex_total).min(max.max(*len));
                }
            }
        } else {
            start = match align {
                MainAlign::Start => 0.0,
                MainAlign::Center => (extra / 2.0).floor(),
                MainAlign::End => extra,
            };
        }
    } else if extra < 0.0 {
        let shrinkable: f32 = lens
            .iter()
            .zip(mins)
            .zip(flex)
            .filter(|(_, f)| **f > 0.0)
            .map(|((l, m), _)| (l - m).max(0.0))
            .sum();
        if shrinkable > 0.0 {
            let ratio = ((-extra) / shrinkable).min(1.0);
            for ((len, m), f) in lens.iter_mut().zip(mins).zip(flex) {
                if *f > 0.0 {
                    *len -= (*len - m).max(0.0) * ratio;
                }
            }
        }
    }
    let mut out = Vec::with_capacity(n);
    let mut pos = start;
    for len in lens {
        let a = pos.round();
        let b = (pos + len).round();
        out.push((a, b - a));
        pos += len + spacing;
    }
    out
}

fn align_cross(align: CrossAlign, avail: f32, wanted: f32) -> (f32, f32) {
    let len = wanted.min(avail);
    match align {
        CrossAlign::Stretch => (0.0, avail),
        CrossAlign::Start => (0.0, len),
        CrossAlign::Center => (((avail - len) / 2.0).round(), len),
        CrossAlign::End => (avail - len, len),
    }
}

/// A row or a column of children.
#[derive(Debug, Clone)]
pub struct Flex {
    axis: Axis,
    spacing: f32,
    padding: Insets,
    cross: CrossAlign,
    main: MainAlign,
    surface: Surface,
}

impl Flex {
    pub fn row() -> Self {
        Self::new(Axis::Horizontal)
    }

    pub fn column() -> Self {
        Self::new(Axis::Vertical)
    }

    pub fn new(axis: Axis) -> Self {
        Self {
            axis,
            spacing: 0.0,
            padding: Insets::ZERO,
            cross: CrossAlign::Stretch,
            main: MainAlign::Start,
            surface: Surface::None,
        }
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }

    pub fn padding(mut self, padding: Insets) -> Self {
        self.padding = padding;
        self
    }

    pub fn cross(mut self, cross: CrossAlign) -> Self {
        self.cross = cross;
        self
    }

    pub fn main(mut self, main: MainAlign) -> Self {
        self.main = main;
        self
    }

    pub fn surface(mut self, surface: Surface) -> Self {
        self.surface = surface;
        self
    }

    fn split(&self, s: Size) -> (f32, f32) {
        match self.axis {
            Axis::Horizontal => (s.w, s.h),
            Axis::Vertical => (s.h, s.w),
        }
    }

    fn join(&self, main: f32, cross: f32) -> Size {
        match self.axis {
            Axis::Horizontal => Size::new(main, cross),
            Axis::Vertical => Size::new(cross, main),
        }
    }

    /// Space the children get offered while measuring.
    fn child_avail(&self, inner_cross: f32) -> Size {
        self.join(f32::INFINITY, inner_cross)
    }
}

impl Widget for Flex {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let inner = Size::new(
            (avail.w - self.padding.horizontal()).max(0.0),
            (avail.h - self.padding.vertical()).max(0.0),
        );
        let (_, inner_cross) = self.split(inner);
        let mut main = 0.0;
        let mut cross: f32 = 0.0;
        let mut count = 0;
        for child in cx.children() {
            if cx.props(child).hidden {
                continue;
            }
            let s = cx.measure(child, self.child_avail(inner_cross));
            let (m, c) = self.split(s);
            main += m;
            cross = cross.max(c);
            count += 1;
        }
        main += self.spacing * (count.max(1) - 1) as f32;
        let s = self.join(main, cross);
        Size::new(
            s.w + self.padding.horizontal(),
            s.h + self.padding.vertical(),
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let inner = rect.inset(self.padding);
        let (inner_main, inner_cross) = self.split(inner.size());
        let mut ids = Vec::new();
        let (mut sizes, mut flex, mut mins, mut crosses, mut maxes) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut longest = Vec::new();
        for child in cx.children() {
            let props = cx.props(child);
            if props.hidden {
                cx.place(child, Rect::new(inner.x, inner.y, 0.0, 0.0));
                continue;
            }
            let s = cx.measure(child, self.child_avail(inner_cross));
            let (m, c) = self.split(s);
            let (min_main, _) = self.split(props.min);
            let (max_main, max_cross) = self.split(props.max);
            longest.push(max_main);
            ids.push(child);
            sizes.push(m);
            flex.push(props.flex.max(0.0));
            mins.push(min_main);
            crosses.push(c);
            maxes.push(max_cross);
        }
        let spans = distribute(
            &sizes,
            &flex,
            &mins,
            &longest,
            inner_main,
            self.spacing,
            self.main,
        );
        for (i, (start, len)) in spans.into_iter().enumerate() {
            let (Some(&id), Some(&c), Some(&max_c)) = (ids.get(i), crosses.get(i), maxes.get(i))
            else {
                continue;
            };
            let (mut cs, mut cl) = align_cross(self.cross, inner_cross, c);
            if cl > max_c {
                cs += ((cl - max_c) / 2.0).round();
                cl = max_c;
            }
            let r = match self.axis {
                Axis::Horizontal => Rect::new(inner.x + start, inner.y + cs, len, cl),
                Axis::Vertical => Rect::new(inner.x + cs, inner.y + start, cl, len),
            };
            cx.place(id, r);
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        paint_surface(p, self.surface, cx.rect);
    }
}

/// Children side by side, in as many lines as they need. Flexible children
/// fill up their line.
#[derive(Debug, Clone)]
pub struct Wrap {
    spacing: f32,
    padding: Insets,
    surface: Surface,
}

/// One child in a line: where it starts, how wide and how high it is.
type Piece = (WidgetId, f32, Size);

impl Wrap {
    pub fn new() -> Self {
        Self {
            spacing: 0.0,
            padding: Insets::ZERO,
            surface: Surface::None,
        }
    }

    /// Space between children, and between lines.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }

    pub fn padding(mut self, padding: Insets) -> Self {
        self.padding = padding;
        self
    }

    pub fn surface(mut self, surface: Surface) -> Self {
        self.surface = surface;
        self
    }

    fn lines(&self, cx: &mut Cx<'_>, width: f32) -> Vec<Vec<Piece>> {
        struct Child {
            id: WidgetId,
            size: Size,
            least: f32,
            most: f32,
            flex: f32,
        }
        let mut lines: Vec<Vec<Child>> = vec![Vec::new()];
        let mut used = 0.0;
        for id in cx.children() {
            let props = cx.props(id);
            if props.hidden {
                cx.place(id, Rect::ZERO);
                continue;
            }
            let size = cx.measure(id, Size::new(width, f32::INFINITY));
            let flex = props.flex.max(0.0);
            // Flexible ones shrink before they start a new line.
            let least = if flex > 0.0 { props.min.w } else { size.w };
            let more = least + if used > 0.0 { self.spacing } else { 0.0 };
            if used > 0.0 && used + more > width + 0.5 {
                lines.push(Vec::new());
                used = least;
            } else {
                used += more;
            }
            if let Some(line) = lines.last_mut() {
                line.push(Child {
                    id,
                    size,
                    least,
                    most: props.max.w,
                    flex,
                });
            }
        }
        lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .map(|line| {
                let of = |f: fn(&Child) -> f32| line.iter().map(f).collect::<Vec<f32>>();
                // Without a width to fill everything keeps its own.
                let natural: f32 = line.iter().map(|c| c.size.w).sum::<f32>()
                    + self.spacing * (line.len() - 1) as f32;
                let avail = if width.is_finite() { width } else { natural };
                let spans = distribute(
                    &of(|c| c.size.w.min(c.most)),
                    &of(|c| c.flex),
                    &of(|c| c.least),
                    &of(|c| c.most),
                    avail,
                    self.spacing,
                    MainAlign::Start,
                );
                line.iter()
                    .zip(spans)
                    .map(|(c, (at, w))| (c.id, at, Size::new(w.min(avail), c.size.h)))
                    .collect()
            })
            .collect()
    }
}

impl Default for Wrap {
    fn default() -> Self {
        Self::new()
    }
}

fn line_height(line: &[Piece]) -> f32 {
    line.iter().map(|(_, _, s)| s.h).fold(0.0, f32::max)
}

impl Widget for Wrap {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let lines = self.lines(cx, (avail.w - self.padding.horizontal()).max(0.0));
        let w = lines
            .iter()
            .filter_map(|l| l.last().map(|(_, at, s)| at + s.w))
            .fold(0.0, f32::max);
        let h: f32 = lines.iter().map(|l| line_height(l)).sum();
        let gaps = self.spacing * (lines.len().max(1) - 1) as f32;
        Size::new(
            w + self.padding.horizontal(),
            h + gaps + self.padding.vertical(),
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let inner = rect.inset(self.padding);
        let mut y = inner.y;
        for line in self.lines(cx, inner.w) {
            let h = line_height(&line);
            for (id, at, size) in line {
                let top = y + ((h - size.h) / 2.0).round();
                cx.place(id, Rect::new(inner.x + at, top, size.w, size.h));
            }
            y += h + self.spacing;
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        paint_surface(p, self.surface, cx.rect);
    }
}

/// Paint one of the container backgrounds.
pub fn paint_surface(p: &mut Painter<'_>, surface: Surface, r: Rect) {
    let theme = p.theme();
    let pal = &theme.palette;
    match surface {
        Surface::None => {}
        Surface::Window => p.fill_rect(r, pal.window),
        Surface::Raised => p.raised(r, pal.panel),
        Surface::Sunken => p.sunken(r, 0.0, pal.field),
        Surface::Chrome => {
            let stops = theme.chrome_stops();
            p.round_rect(r, 0.0, Fill::Vertical(&stops));
            let d = p.dev(r);
            let h = p.hair();
            p.fill_dev(
                crate::geom::IRect::new(d.x, d.y, d.w, h),
                pal.white.with_alpha(28),
            );
            p.fill_dev(
                crate::geom::IRect::new(d.x, d.bottom() - h, d.w, h),
                pal.outline,
            );
        }
    }
}

/// A form: children fill the cells row by row. One column may stretch;
/// cells are vertically centred in their row.
#[derive(Debug, Clone)]
pub struct Grid {
    columns: usize,
    column_spacing: f32,
    row_spacing: f32,
    padding: Insets,
    stretch: Option<usize>,
}

impl Grid {
    pub fn new(columns: usize) -> Self {
        Self {
            columns: columns.max(1),
            column_spacing: 8.0,
            row_spacing: 8.0,
            padding: Insets::ZERO,
            stretch: None,
        }
    }

    pub fn spacing(mut self, column: f32, row: f32) -> Self {
        self.column_spacing = column;
        self.row_spacing = row;
        self
    }

    pub fn padding(mut self, padding: Insets) -> Self {
        self.padding = padding;
        self
    }

    /// The column that takes the remaining width; its cells stretch.
    pub fn stretch(mut self, column: usize) -> Self {
        self.stretch = Some(column);
        self
    }

    /// Column widths and row heights of the visible children.
    fn tracks(&self, cx: &mut Cx<'_>) -> (Vec<f32>, Vec<f32>, Vec<(usize, Size)>) {
        let mut cols = vec![0.0f32; self.columns];
        let mut rows: Vec<f32> = Vec::new();
        let mut cells = Vec::new();
        let mut i = 0;
        for child in cx.children() {
            if cx.props(child).hidden {
                continue;
            }
            let s = cx.measure(child, Size::INFINITE);
            let (c, r) = (i % self.columns, i / self.columns);
            if let Some(w) = cols.get_mut(c) {
                *w = w.max(s.w);
            }
            if rows.len() <= r {
                rows.push(0.0);
            }
            if let Some(h) = rows.get_mut(r) {
                *h = h.max(s.h);
            }
            cells.push((i, s));
            i += 1;
        }
        (cols, rows, cells)
    }
}

impl Widget for Grid {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let (cols, rows, _) = self.tracks(cx);
        let gaps_x = self.column_spacing * (cols.len().max(1) - 1) as f32;
        let gaps_y = self.row_spacing * (rows.len().max(1) - 1) as f32;
        Size::new(
            cols.iter().sum::<f32>() + gaps_x + self.padding.horizontal(),
            rows.iter().sum::<f32>() + gaps_y + self.padding.vertical(),
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let inner = rect.inset(self.padding);
        let (mut cols, rows, cells) = self.tracks(cx);
        let used: f32 =
            cols.iter().sum::<f32>() + self.column_spacing * (cols.len().max(1) - 1) as f32;
        if let Some(w) = self.stretch.and_then(|s| cols.get_mut(s)) {
            *w = (*w + inner.w - used).max(0.0);
        }
        let mut xs = Vec::with_capacity(cols.len());
        let mut x = inner.x;
        for w in &cols {
            xs.push(x);
            x += w + self.column_spacing;
        }
        let mut ys = Vec::with_capacity(rows.len());
        let mut y = inner.y;
        for h in &rows {
            ys.push(y);
            y += h + self.row_spacing;
        }
        let visible: Vec<_> = cx
            .children()
            .into_iter()
            .filter(|&c| !cx.props(c).hidden)
            .collect();
        for (id, (i, size)) in visible.into_iter().zip(cells) {
            let (c, r) = (i % self.columns, i / self.columns);
            let (Some(&cx0), Some(&cw), Some(&ry), Some(&rh)) =
                (xs.get(c), cols.get(c), ys.get(r), rows.get(r))
            else {
                continue;
            };
            let w = if self.stretch == Some(c) {
                cw
            } else {
                size.w.min(cw)
            };
            let h = size.h.min(rh);
            let top = ry + ((rh - h) / 2.0).round();
            cx.place(id, Rect::new(cx0.round(), top.round(), w.round(), h));
        }
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}
}

/// Empty space: fixed, or flexible when given a flex share.
#[derive(Debug, Clone, Copy, Default)]
pub struct Spacer {
    size: Size,
}

impl Spacer {
    pub fn new(w: f32, h: f32) -> Self {
        Self {
            size: Size::new(w, h),
        }
    }

    /// A flexible gap; give it `Props::flex` to push siblings apart.
    pub fn flexible() -> Self {
        Self::default()
    }
}

impl Widget for Spacer {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        self.size
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distributes_extra_space_by_flex() {
        let spans = distribute(
            &[10.0, 10.0, 10.0],
            &[0.0, 1.0, 3.0],
            &[0.0; 3],
            &[f32::INFINITY; 3],
            110.0,
            0.0,
            MainAlign::Start,
        );
        assert_eq!(spans, vec![(0.0, 10.0), (10.0, 30.0), (40.0, 70.0)]);
    }

    #[test]
    fn aligns_when_nothing_flexes() {
        let spans = distribute(
            &[20.0, 20.0],
            &[0.0, 0.0],
            &[0.0; 2],
            &[f32::INFINITY; 3],
            100.0,
            8.0,
            MainAlign::End,
        );
        assert_eq!(spans, vec![(52.0, 20.0), (80.0, 20.0)]);
        let centred = distribute(
            &[20.0],
            &[0.0],
            &[0.0],
            &[f32::INFINITY],
            100.0,
            8.0,
            MainAlign::Center,
        );
        assert_eq!(centred, vec![(40.0, 20.0)]);
    }

    #[test]
    fn shrinks_flexible_children_down_to_min() {
        let spans = distribute(
            &[50.0, 50.0],
            &[0.0, 1.0],
            &[0.0, 30.0],
            &[f32::INFINITY; 3],
            60.0,
            0.0,
            MainAlign::Start,
        );
        assert_eq!(spans, vec![(0.0, 50.0), (50.0, 30.0)]);
    }

    #[test]
    fn rounds_edges_without_gaps() {
        let spans = distribute(
            &[0.0; 3],
            &[1.0; 3],
            &[0.0; 3],
            &[f32::INFINITY; 3],
            100.0,
            0.0,
            MainAlign::Start,
        );
        let mut end = 0.0;
        for (start, len) in spans {
            assert_eq!(start, end);
            assert_eq!(len.fract(), 0.0);
            end = start + len;
        }
        assert_eq!(end, 100.0);
    }

    #[test]
    fn cross_alignment() {
        assert_eq!(align_cross(CrossAlign::Stretch, 40.0, 10.0), (0.0, 40.0));
        assert_eq!(align_cross(CrossAlign::Center, 40.0, 10.0), (15.0, 10.0));
        assert_eq!(align_cross(CrossAlign::End, 40.0, 10.0), (30.0, 10.0));
        assert_eq!(align_cross(CrossAlign::Start, 40.0, 60.0), (0.0, 40.0));
    }
}

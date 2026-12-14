// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Separators, group boxes, images and the busy spinner.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use crate::app::Cx;
use crate::geom::{Point, Rect, Size};
use crate::layout::Axis;
use crate::painter::{Align, Painter};
use crate::widget::{PaintCx, Widget};
use crate::widgets::tooltip::grid_up;

/// An etched line between groups of controls or tool bar sections.
#[derive(Debug, Clone, Copy)]
pub struct Separator {
    axis: Axis,
}

impl Separator {
    /// A line across a column.
    pub fn horizontal() -> Self {
        Self {
            axis: Axis::Horizontal,
        }
    }

    /// A line across a row.
    pub fn vertical() -> Self {
        Self {
            axis: Axis::Vertical,
        }
    }
}

impl Widget for Separator {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        // Across a column the line takes no length of its own and is
        // stretched; in a row it is as tall as the controls beside it.
        let m = &cx.theme().metrics;
        match self.axis {
            Axis::Horizontal => Size::new(0.0, m.spacing),
            Axis::Vertical => Size::new(m.spacing, m.control_height),
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let r = cx.rect;
        match self.axis {
            Axis::Horizontal => p.etched_h(r.x, (r.y + r.h / 2.0 - 1.0).round(), r.w),
            Axis::Vertical => p.etched_v((r.x + r.w / 2.0 - 1.0).round(), r.y, r.h),
        }
    }
}

/// A titled frame around one child, usually a column of controls.
///
/// The title sits above an etched, slightly darker well, so the group reads
/// as one block without a pink or bright surface.
#[derive(Debug, Clone)]
pub struct GroupBox {
    title: String,
}

/// Height of the title line above the frame.
const GROUP_TITLE: f32 = 20.0;

impl GroupBox {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_owned(),
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn set_title(&mut self, cx: &mut Cx<'_>, title: &str) {
        if self.title != title {
            self.title = title.to_owned();
            cx.request_layout();
        }
    }

    fn title_height(&self) -> f32 {
        if self.title.is_empty() {
            0.0
        } else {
            GROUP_TITLE
        }
    }

    fn frame(&self, r: Rect) -> Rect {
        let t = self.title_height();
        Rect::new(r.x, r.y + t, r.w, (r.h - t).max(0.0))
    }
}

impl Widget for GroupBox {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let theme = cx.theme().clone();
        let pad = theme.metrics.padding;
        let extra = Size::new(2.0 * pad, 2.0 * pad + self.title_height());
        let inner = Size::new((avail.w - extra.w).max(0.0), (avail.h - extra.h).max(0.0));
        let child = match cx.children().first() {
            Some(&c) => cx.measure(c, inner),
            None => Size::ZERO,
        };
        let title = cx.text_width(&self.title, theme.fonts.ui_bold).ceil();
        let w = grid_up((child.w + extra.w).max(title + pad), theme.metrics.grid);
        Size::new(w, child.h + extra.h)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let pad = cx.theme().metrics.padding;
        let inner = self.frame(rect).inflate(-pad);
        for (i, c) in cx.children().into_iter().enumerate() {
            // One child; extra children are kept out of sight rather than
            // painted on top of each other.
            let r = if i == 0 { inner } else { Rect::default() };
            cx.place(c, r);
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        if !self.title.is_empty() {
            let color = if cx.disabled {
                pal.text_disabled
            } else {
                pal.text
            };
            let t = Rect::new(
                r.x + m.spacing_small,
                r.y,
                r.w,
                GROUP_TITLE - m.spacing_small,
            );
            p.text(t, &self.title, theme.fonts.ui_bold, color, Align::Start);
        }
        let f = self.frame(r);
        p.round_rect(
            f,
            m.radius,
            crate::painter::Fill::Solid(pal.ink.with_alpha(48)),
        );
        p.etched_frame(f, m.radius);
    }
}

/// What an [`Image`] shows.
#[derive(Debug, Clone)]
enum Source {
    /// A themed icon, rendered sharp for the scale.
    Icon(String),
    Pixmap(Arc<Pixmap>),
}

/// A picture of a fixed logical size: an icon of the theme or a pixmap.
#[derive(Debug, Clone)]
pub struct Image {
    source: Source,
    size: Size,
    dimmed: bool,
}

impl Image {
    /// A themed icon `size` logical pixels square.
    pub fn icon(name: &str, size: f32) -> Self {
        Self {
            source: Source::Icon(name.to_owned()),
            size: Size::new(size, size),
            dimmed: false,
        }
    }

    /// A raster image scaled to `size`.
    pub fn pixmap(pixmap: Arc<Pixmap>, size: Size) -> Self {
        Self {
            source: Source::Pixmap(pixmap),
            size,
            dimmed: false,
        }
    }

    /// Paint at reduced opacity, for placeholders and inactive states.
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    pub fn set_icon(&mut self, cx: &mut Cx<'_>, name: &str) {
        self.source = Source::Icon(name.to_owned());
        cx.request_paint();
    }
}

impl Widget for Image {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        self.size
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let r = cx.rect;
        let at = Rect::new(
            (r.x + (r.w - self.size.w) / 2.0).round(),
            (r.y + (r.h - self.size.h) / 2.0).round(),
            self.size.w,
            self.size.h,
        );
        let opacity = if self.dimmed || cx.disabled { 0.4 } else { 1.0 };
        match &self.source {
            Source::Icon(name) => p.icon(at, name, opacity),
            Source::Pixmap(pix) => p.image(at, pix, opacity),
        }
    }
}

/// One full turn of the spinner star.
const SPIN_PERIOD: Duration = Duration::from_millis(1600);

/// The busy indicator: the PinkStar star turning with a soft pulse. It only
/// animates while it is visible.
#[derive(Debug, Clone, Default)]
pub struct Spinner {
    since: Option<Instant>,
}

impl Spinner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rotation in radians and the pulse in `0.0..=1.0` at `now`.
    fn phase(&self, now: Instant) -> (f32, f32) {
        let since = self.since.unwrap_or(now);
        let t = now.saturating_duration_since(since).as_secs_f32() / SPIN_PERIOD.as_secs_f32();
        let turn = t.fract();
        let pulse = 0.5 - 0.5 * (turn * std::f32::consts::TAU * 2.0).cos();
        (turn * std::f32::consts::TAU, pulse)
    }
}

impl Widget for Spinner {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let s = cx.theme().metrics.spinner;
        Size::new(s, s)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, _rect: Rect) {
        cx.animate();
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let r = cx.rect;
        let s = theme.metrics.spinner.min(r.w).min(r.h);
        let center = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (angle, pulse) = self.phase(cx.now);
        // A dark disc behind the star keeps it readable on any surface.
        let disc = Rect::new(center.x - s / 2.0, center.y - s / 2.0, s, s);
        let ink = theme.palette.ink.with_alpha(90);
        p.round_rect(disc, s / 2.0, crate::painter::Fill::Solid(ink));
        let radius = s * (0.40 + 0.04 * pulse);
        if cx.disabled {
            return;
        }
        p.star(center, radius, angle);
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.since.get_or_insert(now);
        if cx.rect().is_empty() {
            // Hidden: stop, and start over from layout when shown again.
            self.since = None;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::layout::Flex;
    use crate::theme::Theme;
    use crate::widgets::Label;

    fn app() -> App {
        App::new(Theme::default(), Size::new(320.0, 240.0), 1.0).unwrap_or_else(|| panic!("frame"))
    }

    #[test]
    fn group_box_wraps_its_child() {
        let mut app = app();
        let root = app.add(Flex::column());
        let group = app.add_child(root, GroupBox::new("Allgemein"));
        let label = app.add_child(group, Label::new("Name"));
        app.set_root(root);
        app.render();
        let g = app.rect(group).unwrap_or_default();
        let l = app.rect(label).unwrap_or_default();
        let pad = Theme::default().metrics.padding;
        assert_eq!(l.x, g.x + pad);
        assert_eq!(l.y, g.y + GROUP_TITLE + pad);
        assert_eq!(g.bottom(), l.bottom() + pad);
        assert_eq!(g.h % 4.0, 0.0);
    }

    #[test]
    fn separator_takes_no_length() {
        let mut app = app();
        let root = app.add(Flex::column());
        let sep = app.add_child(root, Separator::horizontal());
        app.set_root(root);
        app.render();
        let r = app.rect(sep).unwrap_or_default();
        assert_eq!(r.w, 320.0);
        assert_eq!(r.h, 8.0);
    }

    #[test]
    fn spinner_runs_only_while_shown() {
        let mut app = app();
        let root = app.add(Flex::column());
        let spin = app.add_child(root, Spinner::new());
        app.set_root(root);
        app.render();
        let t = Instant::now();
        app.tick(t);
        assert!(app.animating());
        let (a, _) = app
            .widget::<Spinner>(spin)
            .map(|s| s.phase(t + SPIN_PERIOD / 4))
            .unwrap_or_default();
        assert!((a - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
        app.update_props(spin, |p| p.hidden = true);
        app.tick(t + Duration::from_millis(16));
        assert!(!app.animating());
    }

    #[test]
    fn image_has_its_fixed_size() {
        let mut app = app();
        let root = app.add(Flex::column().cross(crate::layout::CrossAlign::Start));
        let img = app.add_child(root, Image::icon("folder", 48.0));
        app.set_root(root);
        app.render();
        let r = app.rect(img).unwrap_or_default();
        assert_eq!((r.w, r.h), (48.0, 48.0));
    }
}

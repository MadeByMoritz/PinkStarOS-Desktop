// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Plastic drawing primitives on top of tiny-skia.
//!
//! All functions take coordinates in logical pixels and a `scale` that maps
//! them to the physical pixels of the target pixmap, so the same code renders
//! crisp results on HiDPI outputs.

use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, Point, Rect, Shader,
    SpreadMode, Stroke, Transform,
};

use super::theme::Rgba;

/// Create a transparent pixmap for a logical size at `scale`.
///
/// Returns `None` for empty or absurdly large sizes.
pub fn pixmap_for(width: i32, height: i32, scale: f32) -> Option<Pixmap> {
    let w = (width as f32 * scale).round();
    let h = (height as f32 * scale).round();
    if !(1.0..=16384.0).contains(&w) || !(1.0..=16384.0).contains(&h) {
        return None;
    }
    Pixmap::new(w as u32, h as u32)
}

fn solid(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color.to_skia());
    paint.anti_alias = true;
    paint
}

fn gradient(y0: f32, y1: f32, stops: &[(f32, Rgba)]) -> Paint<'static> {
    let fallback = stops
        .first()
        .map(|(_, color)| *color)
        .unwrap_or(Rgba::rgb(0, 0, 0).with_alpha(0));
    let stops: Vec<GradientStop> = stops
        .iter()
        .map(|(pos, color)| GradientStop::new(*pos, color.to_skia()))
        .collect();
    let shader = LinearGradient::new(
        Point::from_xy(0.0, y0),
        Point::from_xy(0.0, y1),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(fallback.to_skia()));
    Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    }
}

/// Fill a rectangle with a solid colour.
pub fn fill_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Rgba, scale: f32) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        let mut paint = solid(color);
        // Axis aligned rectangles on whole logical pixels must not be blurred
        // at integer scales; anti aliasing only matters for fractional scales.
        paint.anti_alias = scale.fract() != 0.0;
        pixmap.fill_rect(rect, &paint, Transform::from_scale(scale, scale), None);
    }
}

/// Fill a rectangle with a vertical gradient. Stop positions are relative to
/// the rectangle (0.0 = top, 1.0 = bottom).
pub fn fill_rect_vgradient(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    stops: &[(f32, Rgba)],
    scale: f32,
) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        let mut paint = gradient(y, y + h, stops);
        paint.anti_alias = scale.fract() != 0.0;
        pixmap.fill_rect(rect, &paint, Transform::from_scale(scale, scale), None);
    }
}

/// Path of a rectangle whose top two corners are rounded with radius `r`.
pub fn rounded_top_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h);
    // Control point distance that approximates a quarter circle with a cubic.
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x, y + h);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h);
    pb.close();
    pb.finish()
}

/// Path of a rectangle with all corners rounded with radius `r`.
pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Fill a path with a solid colour.
pub fn fill_path(pixmap: &mut Pixmap, path: &Path, color: Rgba, scale: f32) {
    pixmap.fill_path(
        path,
        &solid(color),
        FillRule::Winding,
        Transform::from_scale(scale, scale),
        None,
    );
}

/// Fill a path with a vertical gradient between `y0` and `y1`.
pub fn fill_path_vgradient(
    pixmap: &mut Pixmap,
    path: &Path,
    y0: f32,
    y1: f32,
    stops: &[(f32, Rgba)],
    scale: f32,
) {
    pixmap.fill_path(
        path,
        &gradient(y0, y1, stops),
        FillRule::Winding,
        Transform::from_scale(scale, scale),
        None,
    );
}

/// Stroke a path with a solid colour and a width in logical pixels.
pub fn stroke_path(pixmap: &mut Pixmap, path: &Path, color: Rgba, width: f32, scale: f32) {
    let stroke = Stroke {
        width,
        ..Stroke::default()
    };
    pixmap.stroke_path(
        path,
        &solid(color),
        &stroke,
        Transform::from_scale(scale, scale),
        None,
    );
}

/// The four colours of a bevelled edge, from the outside in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bevel {
    pub outline: Rgba,
    pub light: Rgba,
    pub face: Rgba,
    pub shadow: Rgba,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deco::theme::colors;

    #[test]
    fn pixmap_rejects_empty_sizes() {
        assert!(pixmap_for(0, 10, 1.0).is_none());
        assert!(pixmap_for(10, 10, 0.0).is_none());
        assert!(pixmap_for(100_000, 10, 1.0).is_none());
        let p = pixmap_for(10, 20, 1.5);
        assert_eq!(p.map(|p| (p.width(), p.height())), Some((15, 30)));
    }

    #[test]
    fn rect_fill_is_exact_at_integer_scale() {
        let Some(mut p) = pixmap_for(4, 4, 2.0) else {
            panic!("pixmap");
        };
        fill_rect(&mut p, 1.0, 1.0, 1.0, 1.0, colors::PINK, 2.0);
        let px = |x: u32, y: u32| p.pixel(x, y).map(|c| (c.red(), c.alpha()));
        assert_eq!(px(2, 2), Some((0xFF, 0xFF)));
        assert_eq!(px(3, 3), Some((0xFF, 0xFF)));
        assert_eq!(px(1, 1), Some((0, 0)));
        assert_eq!(px(4, 4), Some((0, 0)));
    }

    #[test]
    fn gradient_runs_top_to_bottom() {
        let Some(mut p) = pixmap_for(1, 10, 1.0) else {
            panic!("pixmap");
        };
        fill_rect_vgradient(
            &mut p,
            0.0,
            0.0,
            1.0,
            10.0,
            &[(0.0, colors::WHITE), (1.0, colors::INK)],
            1.0,
        );
        let top = p.pixel(0, 0).map(|c| c.red()).unwrap_or(0);
        let bottom = p.pixel(0, 9).map(|c| c.red()).unwrap_or(255);
        assert!(top > 200 && bottom < 40, "{top} {bottom}");
    }

    #[test]
    fn rounded_paths_exist() {
        assert!(rounded_top_rect(0.0, 0.0, 40.0, 28.0, 6.0).is_some());
        assert!(rounded_rect(0.0, 0.0, 20.0, 20.0, 4.0).is_some());
    }
}

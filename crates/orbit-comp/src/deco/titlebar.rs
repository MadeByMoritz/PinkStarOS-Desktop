// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Window frame: graphite title bar with a pink accent line, dark bevelled
//! borders and three plastic glass buttons.
//!
//! A frame is split into four pieces (title bar, left, right, bottom) so the
//! compositor only keeps thin textures instead of one covering the window.

use tiny_skia::Pixmap;

use super::paint::{self, Bevel};
use super::text::{FontSpec, TextRenderer};
use super::theme::{colors, metrics, Look, Rgba};

/// A button in the title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    Minimize,
    Maximize,
    Close,
}

/// A rectangle in logical pixels relative to the frame origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && y >= f64::from(self.y)
            && x < f64::from(self.x + self.w)
            && y < f64::from(self.y + self.h)
    }
}

/// Everything that changes how a frame looks.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrameStyle {
    pub active: bool,
    pub maximized: bool,
    pub hovered: Option<Button>,
    pub pressed: Option<Button>,
    pub look: Look,
}

/// Bevel colours of the border.
///
/// Active and inactive frames share the black look; only the accent line and
/// the brighter title mark the active window.
pub fn bevel(look: Look) -> Bevel {
    if look.contrast {
        return Bevel {
            outline: colors::WHITE,
            light: Rgba::rgb(0, 0, 0),
            face: Rgba::rgb(0, 0, 0),
            shadow: Rgba::rgb(0, 0, 0),
        };
    }
    Bevel {
        outline: colors::INK,
        light: look.shade(colors::GRAPHITE_LIGHT),
        face: look.shade(colors::GRAPHITE_FACE),
        shadow: look.shade(colors::INK),
    }
}

/// Positions of the buttons for a frame of the given width, right aligned.
pub fn button_areas(frame_width: i32) -> [(Button, Area); 3] {
    let size = metrics::BUTTON_SIZE;
    let y = (metrics::TITLEBAR_HEIGHT - size) / 2;
    let step = size + metrics::BUTTON_SPACING;
    let close_x = frame_width - metrics::BUTTON_MARGIN - size;
    let area = |x| Area {
        x,
        y,
        w: size,
        h: size,
    };
    [
        (Button::Minimize, area(close_x - 2 * step)),
        (Button::Maximize, area(close_x - step)),
        (Button::Close, area(close_x)),
    ]
}

/// The button under a point given relative to the frame origin.
pub fn button_at(frame_width: i32, x: f64, y: f64) -> Option<Button> {
    button_areas(frame_width)
        .into_iter()
        .find(|(_, area)| area.contains(x, y))
        .map(|(button, _)| button)
}

/// Which part of a title bar to paint. The compositor keeps the title bar in
/// two textures: a wide left part with icon and title, cropped to the frame
/// width, and a fixed right part with the buttons. A resize then only needs
/// a new left part when the title has to be shortened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Full,
    Left,
    Right,
}

/// Width of the right title bar part with the three buttons and the corner.
pub const RIGHT_PART: i32 = metrics::BUTTON_MARGIN
    + 3 * metrics::BUTTON_SIZE
    + 2 * metrics::BUTTON_SPACING
    + metrics::TITLE_INSET;

/// Icon and title of a title bar.
pub struct Caption<'a> {
    pub title: &'a str,
    pub icon: Option<&'a Pixmap>,
    /// Room for the title text; `None` uses everything left of the buttons.
    pub room: Option<f32>,
}

/// Left edge of the title text in logical pixels.
pub fn title_x(has_icon: bool) -> f32 {
    let mut x = metrics::TITLE_INSET as f32;
    if has_icon {
        x += (metrics::ICON_SIZE + metrics::ICON_GAP) as f32;
    }
    x
}

/// Paint the title bar (or a part of it) of a frame `width` logical pixels
/// wide.
pub fn paint_titlebar(
    text: &mut TextRenderer,
    width: i32,
    scale: f32,
    caption: &Caption<'_>,
    style: &FrameStyle,
    part: Part,
) -> Option<Pixmap> {
    let height = metrics::TITLEBAR_HEIGHT;
    let mut pixmap = paint::pixmap_for(width, height, scale)?;
    let (w, h) = (width as f32, height as f32);
    let r = metrics::CORNER_RADIUS;
    let contrast = style.look.contrast;
    let bevel = bevel(style.look);
    // Parts are painted as a slice of a wider bar whose other corner lies
    // outside the pixmap.
    let (x0, vw) = match part {
        Part::Full => (0.0, w),
        Part::Left => (0.0, w + 2.0 * r),
        Part::Right => (-2.0 * r, w + 2.0 * r),
    };

    let outer = paint::rounded_top_rect(x0, 0.0, vw, h, r)?;
    paint::fill_path(&mut pixmap, &outer, bevel.outline, scale);
    let stops: [(f32, Rgba); 3] = if contrast {
        [0.0, 0.5, 1.0].map(|at| (at, bevel.face))
    } else {
        [
            (0.0, style.look.shade(colors::GRAPHITE_TOP)),
            (0.5, style.look.shade(colors::GRAPHITE_MID)),
            (1.0, style.look.shade(colors::INK)),
        ]
    };
    let inner = paint::rounded_top_rect(x0 + 1.0, 1.0, vw - 2.0, h - 2.0, r - 1.0)?;
    paint::fill_path_vgradient(&mut pixmap, &inner, 1.0, h - 1.0, &stops, scale);

    if !contrast {
        // Soft sheen on the upper half, then the crisp gloss line on top.
        let sheen =
            paint::rounded_top_rect(x0 + 1.0, 1.0, vw - 2.0, (h / 2.0).floor() - 1.0, r - 1.0)?;
        paint::fill_path_vgradient(
            &mut pixmap,
            &sheen,
            1.0,
            h / 2.0,
            &[
                (0.0, colors::WHITE.with_alpha(40)),
                (1.0, colors::WHITE.with_alpha(0)),
            ],
            scale,
        );
        let gloss = if style.active { 110 } else { 80 };
        paint::fill_rect(
            &mut pixmap,
            x0 + r - 1.0,
            1.0,
            vw - 2.0 * (r - 1.0),
            1.0,
            colors::WHITE.with_alpha(gloss),
            scale,
        );
        paint::fill_rect(
            &mut pixmap,
            x0 + 1.0,
            r,
            1.0,
            h - r - 1.0,
            bevel.light.with_alpha(160),
            scale,
        );
        paint::fill_rect(
            &mut pixmap,
            x0 + vw - 2.0,
            r,
            1.0,
            h - r - 1.0,
            bevel.shadow.with_alpha(200),
            scale,
        );
    }
    if style.active {
        let accent = metrics::ACCENT_LINE as f32;
        paint::fill_rect(
            &mut pixmap,
            x0 + 1.0,
            h - accent,
            vw - 2.0,
            accent,
            style.look.accent,
            scale,
        );
    } else {
        paint::fill_rect(&mut pixmap, x0, h - 1.0, vw, 1.0, bevel.outline, scale);
    }

    let accent = if style.active {
        metrics::ACCENT_LINE as f32
    } else {
        1.0
    };
    if part != Part::Right {
        let text_x = title_x(caption.icon.is_some());
        if let Some(icon) = caption.icon {
            let size = metrics::ICON_SIZE as f32;
            let y = ((h - accent - size) / 2.0).floor();
            let paint = tiny_skia::PixmapPaint {
                quality: tiny_skia::FilterQuality::Bilinear,
                ..Default::default()
            };
            // The icon is loaded at the physical size; place it on whole pixels.
            let px = (metrics::TITLE_INSET as f32 * scale).round() as i32;
            let py = (y * scale).round() as i32;
            let factor = (size * scale) / icon.width().max(1) as f32;
            let transform = if (factor - 1.0).abs() < f32::EPSILON {
                tiny_skia::Transform::identity()
            } else {
                tiny_skia::Transform::from_scale(factor, factor)
            };
            pixmap.draw_pixmap(px, py, icon.as_ref(), &paint, transform, None);
        }
        let max_width = caption.room.unwrap_or((width - RIGHT_PART) as f32 - text_x);
        if max_width > 8.0 && !caption.title.is_empty() {
            let font = FontSpec::semibold(metrics::UI_FONT_PX);
            let y = ((h - accent - font.line_height()) / 2.0).floor();
            let (color, shadow) = if style.active {
                (colors::WHITE, colors::INK.with_alpha(200))
            } else {
                (
                    if contrast {
                        colors::WHITE.mix(colors::INK, 0.12)
                    } else {
                        colors::INACTIVE_TEXT
                    },
                    colors::INK.with_alpha(200),
                )
            };
            text.draw_line(
                &mut pixmap,
                caption.title,
                text_x,
                y + 1.0,
                max_width,
                font,
                shadow,
                scale,
            );
            text.draw_line(
                &mut pixmap,
                caption.title,
                text_x,
                y,
                max_width,
                font,
                color,
                scale,
            );
        }
    }
    if part != Part::Left {
        for (button, area) in button_areas(width) {
            if area.x >= 0 {
                paint_button(&mut pixmap, button, area, style, scale);
            }
        }
    }
    Some(pixmap)
}

fn paint_button(pixmap: &mut Pixmap, button: Button, area: Area, style: &FrameStyle, scale: f32) {
    let x = area.x as f32;
    let y = area.y as f32;
    let s = area.w as f32;
    let hovered = style.hovered == Some(button);
    let pressed = style.pressed == Some(button);
    let close_hot = button == Button::Close && (hovered || pressed);

    let look = style.look;
    let Look {
        accent, contrast, ..
    } = look;
    let black = Rgba::rgb(0, 0, 0);
    let (outline, mut top, mut mid, mut bottom, glyph) = if close_hot {
        (
            accent.mix(black, 0.55),
            accent.mix(colors::WHITE, 0.42),
            accent,
            accent.mix(black, 0.25),
            colors::WHITE,
        )
    } else if contrast {
        (colors::WHITE, black, black, black, colors::WHITE)
    } else {
        (
            colors::INK,
            look.shade(colors::BUTTON_TOP),
            look.shade(colors::GRAPHITE_FACE),
            look.shade(colors::BUTTON_BOTTOM),
            if style.active {
                colors::WHITE
            } else {
                colors::LIGHT_GRAY
            },
        )
    };
    let glyph_shadow = colors::INK.with_alpha(200);
    if hovered && !close_hot {
        top = top.mix(colors::WHITE, 0.2);
        mid = mid.mix(colors::WHITE, 0.15);
        bottom = bottom.mix(colors::WHITE, 0.1);
    }
    if pressed {
        // A pressed plastic button looks lit from below.
        std::mem::swap(&mut top, &mut bottom);
    }

    if let Some(body) = paint::rounded_rect(x, y, s, s, metrics::BUTTON_RADIUS) {
        paint::fill_path(pixmap, &body, outline, scale);
    }
    if let Some(face) = paint::rounded_rect(
        x + 1.0,
        y + 1.0,
        s - 2.0,
        s - 2.0,
        metrics::BUTTON_RADIUS - 1.0,
    ) {
        paint::fill_path_vgradient(
            pixmap,
            &face,
            y + 1.0,
            y + s - 1.0,
            &[(0.0, top), (0.5, mid), (1.0, bottom)],
            scale,
        );
    }
    if !pressed && (!contrast || close_hot) {
        if let Some(gloss) = paint::rounded_rect(x + 2.0, y + 2.0, s - 4.0, s / 2.0 - 2.0, 3.0) {
            paint::fill_path_vgradient(
                pixmap,
                &gloss,
                y + 2.0,
                y + s / 2.0,
                &[
                    (
                        0.0,
                        colors::WHITE.with_alpha(if close_hot { 130 } else { 70 }),
                    ),
                    (
                        1.0,
                        colors::WHITE.with_alpha(if close_hot { 30 } else { 8 }),
                    ),
                ],
                scale,
            );
        }
    }

    let offset = if pressed { 1.0 } else { 0.0 };
    paint_glyph(
        pixmap,
        button,
        style.maximized,
        x + offset,
        y + 1.0 + offset,
        glyph_shadow,
        scale,
    );
    paint_glyph(
        pixmap,
        button,
        style.maximized,
        x + offset,
        y + offset,
        glyph,
        scale,
    );
}

fn paint_glyph(
    pixmap: &mut Pixmap,
    button: Button,
    maximized: bool,
    x: f32,
    y: f32,
    color: Rgba,
    scale: f32,
) {
    let mut rect = |dx: f32, dy: f32, w: f32, h: f32| {
        paint::fill_rect(pixmap, x + dx, y + dy, w, h, color, scale)
    };
    match button {
        Button::Minimize => rect(6.0, 12.0, 8.0, 2.0),
        Button::Maximize if maximized => {
            // Restore: two overlapping windows.
            rect(8.0, 5.0, 7.0, 2.0);
            rect(14.0, 7.0, 1.0, 5.0);
            rect(5.0, 8.0, 7.0, 2.0);
            rect(5.0, 10.0, 1.0, 5.0);
            rect(11.0, 10.0, 1.0, 5.0);
            rect(5.0, 14.0, 7.0, 1.0);
        }
        Button::Maximize => {
            rect(6.0, 6.0, 8.0, 2.0);
            rect(6.0, 8.0, 1.0, 6.0);
            rect(13.0, 8.0, 1.0, 6.0);
            rect(6.0, 13.0, 8.0, 1.0);
        }
        Button::Close => {
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(x + 6.5, y + 6.5);
            pb.line_to(x + 13.5, y + 13.5);
            pb.move_to(x + 13.5, y + 6.5);
            pb.line_to(x + 6.5, y + 13.5);
            if let Some(path) = pb.finish() {
                paint::stroke_path(pixmap, &path, color, 2.0, scale);
            }
        }
    }
}

/// Paint a vertical border piece of `height` logical pixels. Left is lit
/// outside, right is in shadow; the inner edge is inverted so the client
/// looks inset.
pub fn paint_side(height: i32, scale: f32, look: Look, right: bool) -> Option<Pixmap> {
    let mut pixmap = paint::pixmap_for(metrics::BORDER, height, scale)?;
    let b = bevel(look);
    let columns = if right {
        [b.light, b.face, b.shadow, b.outline]
    } else {
        [b.outline, b.light, b.face, b.shadow]
    };
    for (x, color) in columns.into_iter().enumerate() {
        paint::fill_rect(&mut pixmap, x as f32, 0.0, 1.0, height as f32, color, scale);
    }
    Some(pixmap)
}

/// Paint the bottom border spanning the full frame width, with mitred
/// corners.
pub fn paint_bottom(width: i32, scale: f32, look: Look) -> Option<Pixmap> {
    let mut pixmap = paint::pixmap_for(width, metrics::BORDER, scale)?;
    let b = bevel(look);
    let w = width as f32;
    let left = [b.outline, b.light, b.face, b.shadow];
    let right = [b.light, b.face, b.shadow, b.outline];
    for (i, (l, r)) in left.into_iter().zip(right).enumerate() {
        paint::fill_rect(&mut pixmap, i as f32, 0.0, 1.0, 4.0, l, scale);
        paint::fill_rect(&mut pixmap, w - 4.0 + i as f32, 0.0, 1.0, 4.0, r, scale);
    }
    // Rows from the client edge outwards; each row is one pixel wider on both
    // sides, which yields a 45 degree mitre in the corners.
    for (row, color) in [b.light, b.face, b.shadow, b.outline]
        .into_iter()
        .enumerate()
    {
        let inset = (3 - row) as f32;
        paint::fill_rect(
            &mut pixmap,
            inset,
            row as f32,
            w - 2.0 * inset,
            1.0,
            color,
            scale,
        );
    }
    Some(pixmap)
}

/// The bottom border as three pieces that fit every frame width: the two
/// mitred corners and one column of the straight part between them, which
/// the compositor stretches.
pub fn paint_bottom_pieces(scale: f32, look: Look) -> Option<[Pixmap; 3]> {
    let b = metrics::BORDER;
    // The strip must end on a whole device pixel, otherwise its last column
    // is only partly covered and the right corner shines through. With
    // fractional scales that takes a longer straight part.
    let whole = |w: i32| {
        let px = w as f32 * scale;
        (px - px.round()).abs() < 1e-3
    };
    let straight = (1..=20).find(|n| whole(2 * b + n)).unwrap_or(1);
    let strip = paint_bottom(2 * b + straight, scale, look)?;
    let corner = ((b as f32 * scale).round() as i32).max(1);
    let width = strip.width() as i32;
    let cut = |from: i32, to: i32| {
        strip.clone_rect(tiny_skia::IntRect::from_ltrb(
            from,
            0,
            to,
            strip.height() as i32,
        )?)
    };
    Some([
        cut(0, corner)?,
        cut(width / 2, width / 2 + 1)?,
        cut(width - corner, width)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(title: &str) -> Caption<'_> {
        Caption {
            title,
            icon: None,
            room: None,
        }
    }

    #[test]
    fn parts_join_seamlessly() {
        let mut text = TextRenderer::new();
        let st = style(true);
        let full = paint_titlebar(&mut text, 300, 1.0, &cap(""), &st, Part::Full);
        let left = paint_titlebar(&mut text, 300, 1.0, &cap(""), &st, Part::Left);
        let right = paint_titlebar(&mut text, RIGHT_PART, 1.0, &cap(""), &st, Part::Right);
        let (Some(full), Some(left), Some(right)) = (full, left, right) else {
            panic!("titlebar parts");
        };
        // Left part matches the full bar left of the buttons, the right part
        // matches its right end.
        for y in 0..28 {
            assert_eq!(full.pixel(10, y), left.pixel(10, y));
            let x = 300 - RIGHT_PART as u32 + 2;
            assert_eq!(full.pixel(x, y), right.pixel(2, y));
            assert_eq!(full.pixel(299, y), right.pixel(RIGHT_PART as u32 - 1, y));
        }
    }

    fn style(active: bool) -> FrameStyle {
        FrameStyle {
            active,
            maximized: false,
            hovered: None,
            pressed: None,
            look: Look::default(),
        }
    }

    #[test]
    fn buttons_are_right_aligned_on_grid() {
        let areas = button_areas(400);
        assert_eq!(areas[2].1.x + areas[2].1.w + metrics::BUTTON_MARGIN, 400);
        assert_eq!(
            areas[1].1.x + areas[1].1.w + metrics::BUTTON_SPACING,
            areas[2].1.x
        );
        for (_, area) in areas {
            assert_eq!(area.y, 4);
        }
    }

    #[test]
    fn hit_test_finds_buttons() {
        let close = button_areas(300)[2].1;
        assert_eq!(
            button_at(300, f64::from(close.x) + 1.0, f64::from(close.y) + 1.0),
            Some(Button::Close)
        );
        assert_eq!(button_at(300, 10.0, 10.0), None);
    }

    #[test]
    fn titlebar_corners_and_accent() {
        let mut text = TextRenderer::new();
        let Some(p) = paint_titlebar(&mut text, 200, 1.0, &cap("foot"), &style(true), Part::Full)
        else {
            panic!("titlebar");
        };
        assert_eq!((p.width(), p.height()), (200, 28));
        let px = |x, y| {
            p.pixel(x, y)
                .map(|c| (c.red(), c.green(), c.blue(), c.alpha()))
        };
        assert_eq!(px(0, 0).map(|c| c.3), Some(0));
        assert_eq!(px(199, 0).map(|c| c.3), Some(0));
        assert_eq!(px(100, 0).map(|c| c.3), Some(255));
        let pink = colors::PINK;
        assert_eq!(px(100, 27), Some((pink.r, pink.g, pink.b, 255)));
        let Some(q) = paint_titlebar(&mut text, 200, 1.0, &cap("foot"), &style(false), Part::Full)
        else {
            panic!("titlebar");
        };
        assert_ne!(q.pixel(100, 27).map(|c| c.red()), Some(pink.r));
        // Inactive frames keep the same dark body.
        assert_eq!(
            q.pixel(100, 14).map(|c| c.red()),
            p.pixel(100, 14).map(|c| c.red())
        );
    }

    #[test]
    fn the_look_of_the_settings_shows() {
        let mut text = TextRenderer::new();
        let mut st = style(true);
        st.look = Look {
            accent: Rgba::rgb(0x3D, 0x8B, 0xFF),
            contrast: true,
            black: false,
        };
        let Some(p) = paint_titlebar(&mut text, 200, 1.0, &cap(""), &st, Part::Full) else {
            panic!("titlebar");
        };
        let rgb = |x, y| p.pixel(x, y).map(|c| (c.red(), c.green(), c.blue()));
        assert_eq!(rgb(60, 27), Some((0x3D, 0x8B, 0xFF)));
        assert_eq!(rgb(60, 0), Some((255, 255, 255)));
        assert_eq!(rgb(60, 14), Some((0, 0, 0)));
    }

    #[test]
    fn titlebar_scales() {
        let mut text = TextRenderer::new();
        let p = paint_titlebar(&mut text, 100, 2.0, &cap("x"), &style(true), Part::Full);
        assert_eq!(p.map(|p| (p.width(), p.height())), Some((200, 56)));
    }

    #[test]
    fn borders_have_expected_sizes() {
        assert_eq!(
            paint_side(50, 1.0, Look::default(), false).map(|p| (p.width(), p.height())),
            Some((4, 50))
        );
        assert_eq!(
            paint_bottom(90, 1.5, Look::default()).map(|p| (p.width(), p.height())),
            Some((135, 6))
        );
        assert!(paint_bottom(0, 1.0, Look::default()).is_none());
    }

    #[test]
    fn bottom_pieces_rebuild_the_full_border() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let Some([left, middle, right]) = paint_bottom_pieces(scale, Look::default()) else {
                panic!("pieces");
            };
            let Some(full) = paint_bottom(60, scale, Look::default()) else {
                panic!("bottom");
            };
            let corner = (4.0 * scale) as u32;
            assert_eq!((left.width(), left.height()), (corner, corner));
            assert_eq!(right.width(), corner);
            assert_eq!(middle.height(), corner);
            for y in 0..corner {
                for x in 0..corner {
                    assert_eq!(left.pixel(x, y), full.pixel(x, y));
                    assert_eq!(right.pixel(x, y), full.pixel(full.width() - corner + x, y));
                }
                // The straight part is the same in every column.
                assert_eq!(middle.pixel(0, y), full.pixel(full.width() / 2, y));
            }
        }
    }

    #[test]
    fn bottom_corner_is_mitred() {
        let Some(p) = paint_bottom(20, 1.0, Look::default()) else {
            panic!("bottom");
        };
        let b = bevel(Look::default());
        let rgb = |x, y| p.pixel(x, y).map(|c| (c.red(), c.green(), c.blue()));
        let outline = Some((b.outline.r, b.outline.g, b.outline.b));
        assert_eq!(rgb(0, 0), outline);
        assert_eq!(rgb(10, 3), outline);
        assert_eq!(rgb(10, 0), Some((b.light.r, b.light.g, b.light.b)));
    }
}

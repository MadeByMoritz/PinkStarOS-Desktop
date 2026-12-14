// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Window frame of the design language: title bar, bevelled borders and the
//! three plastic buttons.
//!
//! A frame is split into four pieces (title bar, left, right, bottom) so that
//! the compositor only keeps thin textures around instead of one that covers
//! the whole window.

use tiny_skia::Pixmap;

use crate::paint::{self, Bevel};
use crate::text::{FontSpec, TextRenderer};
use crate::theme::{colors, metrics, Rgba};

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
}

/// Bevel colours of the border for the active or inactive state.
pub fn bevel(active: bool) -> Bevel {
    if active {
        Bevel {
            outline: colors::INK,
            light: colors::GRAPHITE_LIGHT,
            face: colors::GRAPHITE_FACE,
            shadow: colors::INK,
        }
    } else {
        Bevel {
            outline: colors::GRAPHITE_LIGHT,
            light: colors::INACTIVE_LIGHT,
            face: colors::INACTIVE_MID,
            shadow: colors::INACTIVE_SHADOW,
        }
    }
}

/// Positions of the buttons for a frame of the given width, right aligned.
pub fn button_areas(frame_width: i32) -> [(Button, Area); 3] {
    let size = metrics::BUTTON_SIZE;
    let y = (metrics::TITLEBAR_HEIGHT - size) / 2;
    let step = size + metrics::BUTTON_SPACING;
    let close_x = frame_width - metrics::BUTTON_MARGIN - size;
    [
        (
            Button::Minimize,
            Area {
                x: close_x - 2 * step,
                y,
                w: size,
                h: size,
            },
        ),
        (
            Button::Maximize,
            Area {
                x: close_x - step,
                y,
                w: size,
                h: size,
            },
        ),
        (
            Button::Close,
            Area {
                x: close_x,
                y,
                w: size,
                h: size,
            },
        ),
    ]
}

/// The button under a point given relative to the frame origin.
pub fn button_at(frame_width: i32, x: f64, y: f64) -> Option<Button> {
    button_areas(frame_width)
        .into_iter()
        .find(|(_, area)| area.contains(x, y))
        .map(|(button, _)| button)
}

/// Paint the title bar of a frame `width` logical pixels wide.
pub fn paint_titlebar(
    text: &mut TextRenderer,
    width: i32,
    scale: f32,
    title: &str,
    style: &FrameStyle,
) -> Option<Pixmap> {
    let height = metrics::TITLEBAR_HEIGHT;
    let mut pixmap = paint::pixmap_for(width, height, scale)?;
    let (w, h) = (width as f32, height as f32);
    let r = metrics::CORNER_RADIUS;
    let bevel = bevel(style.active);

    let outer = paint::rounded_top_rect(0.0, 0.0, w, h, r)?;
    paint::fill_path(&mut pixmap, &outer, bevel.outline, scale);

    let stops: [(f32, Rgba); 3] = if style.active {
        [
            (0.0, colors::GRAPHITE_TOP),
            (0.5, colors::GRAPHITE_MID),
            (1.0, colors::INK),
        ]
    } else {
        [
            (0.0, colors::INACTIVE_TOP),
            (0.45, colors::INACTIVE_MID),
            (1.0, colors::INACTIVE_BOTTOM),
        ]
    };
    let inner = paint::rounded_top_rect(1.0, 1.0, w - 2.0, h - 2.0, r - 1.0)?;
    paint::fill_path_vgradient(&mut pixmap, &inner, 1.0, h - 1.0, &stops, scale);

    // Plastic sheen on the upper half, then the crisp gloss line on top.
    let sheen = paint::rounded_top_rect(1.0, 1.0, w - 2.0, (h / 2.0).floor() - 1.0, r - 1.0)?;
    paint::fill_path_vgradient(
        &mut pixmap,
        &sheen,
        1.0,
        h / 2.0,
        &[
            (
                0.0,
                colors::WHITE.with_alpha(if style.active { 40 } else { 50 }),
            ),
            (1.0, colors::WHITE.with_alpha(0)),
        ],
        scale,
    );
    let gloss_alpha = if style.active { 110 } else { 90 };
    paint::fill_rect(
        &mut pixmap,
        r - 1.0,
        1.0,
        w - 2.0 * (r - 1.0),
        1.0,
        colors::WHITE.with_alpha(gloss_alpha),
        scale,
    );

    // Bevel edges along the sides and the separating line to the client.
    paint::fill_rect(
        &mut pixmap,
        1.0,
        r,
        1.0,
        h - r - 1.0,
        bevel.light.with_alpha(160),
        scale,
    );
    paint::fill_rect(
        &mut pixmap,
        w - 2.0,
        r,
        1.0,
        h - r - 1.0,
        bevel.shadow.with_alpha(200),
        scale,
    );
    if style.active {
        let accent = metrics::ACCENT_LINE as f32;
        paint::fill_rect(
            &mut pixmap,
            1.0,
            h - accent,
            w - 2.0,
            accent,
            colors::PINK,
            scale,
        );
    } else {
        paint::fill_rect(&mut pixmap, 0.0, h - 1.0, w, 1.0, bevel.outline, scale);
    }

    let buttons = button_areas(width);
    let first_button_x = buttons[0].1.x;
    let title_x = metrics::TITLE_INSET as f32;
    let max_width = (first_button_x - 2 * metrics::TITLE_INSET) as f32;
    if max_width > 8.0 && !title.is_empty() {
        let font = FontSpec::ui_semibold(metrics::UI_FONT_PX);
        let line_height = (font.size * 1.25).ceil();
        let y = ((h - line_height) / 2.0).floor();
        let (color, shadow) = if style.active {
            (colors::WHITE, colors::INK.with_alpha(200))
        } else {
            (colors::INACTIVE_TEXT, colors::INK.with_alpha(90))
        };
        text.draw_line(
            &mut pixmap,
            title,
            title_x,
            y + 1.0,
            max_width,
            font,
            shadow,
            scale,
        );
        text.draw_line(
            &mut pixmap,
            title,
            title_x,
            y,
            max_width,
            font,
            color,
            scale,
        );
    }

    for (button, area) in buttons {
        if area.x < metrics::TITLE_INSET {
            continue;
        }
        paint_button(&mut pixmap, button, area, style, scale);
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
    let (outline, mut top, mut mid, mut bottom, glyph, glyph_shadow) = if close_hot {
        (
            colors::WINE,
            Rgba::rgb(0xFF, 0x8F, 0xB3),
            colors::PINK,
            colors::PINK_DARK,
            colors::WHITE,
            colors::WINE.with_alpha(160),
        )
    } else if style.active {
        (
            colors::INK,
            colors::GLASS_TOP,
            colors::LIGHT_GRAY,
            colors::GLASS_BOTTOM,
            colors::INK,
            colors::WHITE.with_alpha(140),
        )
    } else {
        (
            colors::GRAPHITE_TOP,
            colors::INACTIVE_LIGHT,
            colors::INACTIVE_TOP,
            colors::INACTIVE_BOTTOM,
            colors::GRAPHITE_TOP,
            colors::WHITE.with_alpha(60),
        )
    };
    if hovered && !close_hot {
        top = top.mix(colors::WHITE, 0.3);
        mid = mid.mix(colors::WHITE, 0.25);
        bottom = bottom.mix(colors::WHITE, 0.15);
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
    if !pressed {
        if let Some(gloss) = paint::rounded_rect(x + 2.0, y + 2.0, s - 4.0, s / 2.0 - 2.0, 3.0) {
            paint::fill_path_vgradient(
                pixmap,
                &gloss,
                y + 2.0,
                y + s / 2.0,
                &[
                    (0.0, colors::WHITE.with_alpha(130)),
                    (1.0, colors::WHITE.with_alpha(30)),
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
    match button {
        Button::Minimize => paint::fill_rect(pixmap, x + 6.0, y + 12.0, 8.0, 2.0, color, scale),
        Button::Maximize if maximized => {
            // Restore: two overlapping windows.
            paint::fill_rect(pixmap, x + 8.0, y + 5.0, 7.0, 2.0, color, scale);
            paint::fill_rect(pixmap, x + 14.0, y + 7.0, 1.0, 5.0, color, scale);
            paint::fill_rect(pixmap, x + 5.0, y + 8.0, 7.0, 2.0, color, scale);
            paint::fill_rect(pixmap, x + 5.0, y + 10.0, 1.0, 5.0, color, scale);
            paint::fill_rect(pixmap, x + 11.0, y + 10.0, 1.0, 5.0, color, scale);
            paint::fill_rect(pixmap, x + 5.0, y + 14.0, 7.0, 1.0, color, scale);
        }
        Button::Maximize => {
            paint::fill_rect(pixmap, x + 6.0, y + 6.0, 8.0, 2.0, color, scale);
            paint::fill_rect(pixmap, x + 6.0, y + 8.0, 1.0, 6.0, color, scale);
            paint::fill_rect(pixmap, x + 13.0, y + 8.0, 1.0, 6.0, color, scale);
            paint::fill_rect(pixmap, x + 6.0, y + 13.0, 8.0, 1.0, color, scale);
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

/// Paint a vertical border piece of `height` logical pixels. The left piece
/// is lit (light edge outside), the right piece is in shadow; both have the
/// inverse edge towards the client so the client looks inset.
pub fn paint_side(height: i32, scale: f32, active: bool, right: bool) -> Option<Pixmap> {
    let mut pixmap = paint::pixmap_for(metrics::BORDER, height, scale)?;
    let b = bevel(active);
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

/// Paint the bottom border piece spanning the full frame width, including the
/// mitred bottom corners.
pub fn paint_bottom(width: i32, scale: f32, active: bool) -> Option<Pixmap> {
    let border = metrics::BORDER;
    let mut pixmap = paint::pixmap_for(width, border, scale)?;
    let b = bevel(active);
    let w = width as f32;
    let left = [b.outline, b.light, b.face, b.shadow];
    let right = [b.light, b.face, b.shadow, b.outline];
    for i in 0..4 {
        paint::fill_rect(&mut pixmap, i as f32, 0.0, 1.0, 4.0, left[i], scale);
        paint::fill_rect(
            &mut pixmap,
            w - 4.0 + i as f32,
            0.0,
            1.0,
            4.0,
            right[i],
            scale,
        );
    }
    // Rows from the client edge outwards; each row is one pixel wider on both
    // sides, which yields a 45 degree mitre in the corners.
    let rows = [b.light, b.face, b.shadow, b.outline];
    for (row, color) in rows.into_iter().enumerate() {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn style(active: bool) -> FrameStyle {
        FrameStyle {
            active,
            maximized: false,
            hovered: None,
            pressed: None,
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
            assert_eq!(area.w, metrics::BUTTON_SIZE);
        }
    }

    #[test]
    fn hit_test_finds_buttons() {
        let areas = button_areas(300);
        let close = areas[2].1;
        assert_eq!(
            button_at(300, f64::from(close.x) + 1.0, f64::from(close.y) + 1.0),
            Some(Button::Close)
        );
        assert_eq!(button_at(300, 10.0, 10.0), None);
        assert_eq!(button_at(300, f64::from(close.x) - 2.0, 10.0), None);
    }

    #[test]
    fn titlebar_has_rounded_transparent_corners() {
        let mut text = TextRenderer::new();
        let Some(p) = paint_titlebar(&mut text, 200, 1.0, "foot", &style(true)) else {
            panic!("titlebar");
        };
        assert_eq!((p.width(), p.height()), (200, 28));
        let alpha = |x, y| p.pixel(x, y).map(|c| c.alpha()).unwrap_or(0);
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(199, 0), 0);
        assert_eq!(alpha(100, 0), 255);
        assert_eq!(alpha(0, 27), 255);
    }

    #[test]
    fn active_and_inactive_differ() {
        let mut text = TextRenderer::new();
        let a = paint_titlebar(&mut text, 120, 1.0, "x", &style(true)).map(|p| p.data().to_vec());
        let b = paint_titlebar(&mut text, 120, 1.0, "x", &style(false)).map(|p| p.data().to_vec());
        assert!(a.is_some() && b.is_some());
        assert_ne!(a, b);
    }

    #[test]
    fn titlebar_scales() {
        let mut text = TextRenderer::new();
        let p = paint_titlebar(&mut text, 100, 2.0, "x", &style(true));
        assert_eq!(p.map(|p| (p.width(), p.height())), Some((200, 56)));
    }

    #[test]
    fn borders_have_expected_sizes() {
        assert_eq!(
            paint_side(50, 1.0, true, false).map(|p| (p.width(), p.height())),
            Some((4, 50))
        );
        assert_eq!(
            paint_bottom(90, 1.5, false).map(|p| (p.width(), p.height())),
            Some((135, 6))
        );
        assert!(paint_bottom(0, 1.0, true).is_none());
    }

    #[test]
    fn bottom_corner_is_mitred() {
        let Some(p) = paint_bottom(20, 1.0, true) else {
            panic!("bottom");
        };
        let rgb = |x, y| p.pixel(x, y).map(|c| (c.red(), c.green(), c.blue()));
        let b = bevel(true);
        let outline = Some((b.outline.r, b.outline.g, b.outline.b));
        assert_eq!(rgb(0, 0), outline);
        assert_eq!(rgb(10, 3), outline);
        let light = Some((b.light.r, b.light.g, b.light.b));
        assert_eq!(rgb(10, 0), light);
    }
}

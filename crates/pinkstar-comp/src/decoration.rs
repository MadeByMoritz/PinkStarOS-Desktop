// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Server side decorations: cached frame textures per window.
//!
//! The four frame pieces are painted with `pinkstar-kit` into CPU memory and
//! handed to Smithay as `MemoryRenderBuffer`s, which upload them once per
//! renderer and only again after a repaint. A repaint happens only when the
//! size, scale, title or state of the frame changes.

use crate::deco::text::TextRenderer;
use crate::deco::theme::metrics;
use crate::deco::titlebar::{self, Button, FrameStyle};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::{
    MemoryRenderBuffer, MemoryRenderBufferRenderElement,
};
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::ImportMem;
use smithay::utils::{Logical, Point, Rectangle, Size, Transform};
use tiny_skia::Pixmap;

use crate::layout::Rect;

/// Convert a premultiplied RGBA pixmap into a render buffer.
pub fn pixmap_to_buffer(pixmap: &Pixmap, opaque: bool) -> MemoryRenderBuffer {
    pixmap_to_buffer_scaled(pixmap, 1, opaque)
}

/// Like [`pixmap_to_buffer`] for a pixmap painted at an integer buffer scale.
pub fn pixmap_to_buffer_scaled(pixmap: &Pixmap, scale: i32, opaque: bool) -> MemoryRenderBuffer {
    let size = (pixmap.width() as i32, pixmap.height() as i32);
    let opaque_regions = opaque.then(|| vec![Rectangle::from_size(size.into())]);
    MemoryRenderBuffer::from_slice(
        pixmap.data(),
        Fourcc::Abgr8888,
        size,
        scale,
        Transform::Normal,
        opaque_regions,
    )
}

#[derive(Debug, Clone, PartialEq)]
struct Key {
    width: i32,
    height: i32,
    scale: u64,
    title: String,
    icon: Option<u64>,
    style: FrameStyle,
}

struct Piece {
    buffer: MemoryRenderBuffer,
    /// Pixel size of the buffer.
    pixels: (i32, i32),
    /// Offset from the frame origin and size, in logical pixels.
    area: Rect,
}

/// Cached frame of one window.
#[derive(Default)]
pub struct Decoration {
    key: Option<Key>,
    pieces: Vec<Piece>,
    pub hovered: Option<Button>,
    pub pressed: Option<Button>,
}

/// What the title bar shows.
pub struct Caption<'a> {
    pub title: &'a str,
    pub icon: Option<&'a Pixmap>,
    pub active: bool,
    pub maximized: bool,
}

impl Decoration {
    /// Make sure the textures match the frame; repaints only on change.
    pub fn update(
        &mut self,
        text: &mut TextRenderer,
        frame: Rect,
        scale: f64,
        caption: Caption<'_>,
    ) {
        let Caption {
            title,
            icon,
            active,
            maximized,
        } = caption;
        let style = FrameStyle {
            active,
            maximized,
            hovered: self.hovered,
            pressed: self.pressed,
        };
        let key = Key {
            width: frame.w,
            height: frame.h,
            scale: scale.to_bits(),
            title: title.to_owned(),
            icon: icon.map(icon_id),
            style,
        };
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let s = scale as f32;
        let t = metrics::TITLEBAR_HEIGHT;
        let b = metrics::BORDER;
        let side_h = (frame.h - t - b).max(0);
        let mut pieces = Vec::with_capacity(4);
        if let Some(p) = titlebar::paint_titlebar(text, frame.w, s, title, icon, &key.style) {
            pieces.push(Piece {
                pixels: (p.width() as i32, p.height() as i32),
                buffer: pixmap_to_buffer(&p, false),
                area: Rect::new(0, 0, frame.w, t),
            });
        }
        if let Some(p) = titlebar::paint_side(side_h, s, active, false) {
            pieces.push(Piece {
                pixels: (p.width() as i32, p.height() as i32),
                buffer: pixmap_to_buffer(&p, true),
                area: Rect::new(0, t, b, side_h),
            });
        }
        if let Some(p) = titlebar::paint_side(side_h, s, active, true) {
            pieces.push(Piece {
                pixels: (p.width() as i32, p.height() as i32),
                buffer: pixmap_to_buffer(&p, true),
                area: Rect::new(frame.w - b, t, b, side_h),
            });
        }
        if let Some(p) = titlebar::paint_bottom(frame.w, s, active) {
            pieces.push(Piece {
                pixels: (p.width() as i32, p.height() as i32),
                buffer: pixmap_to_buffer(&p, true),
                area: Rect::new(0, frame.h - b, frame.w, b),
            });
        }
        self.pieces = pieces;
        self.key = Some(key);
    }

    /// Render elements for a frame whose origin is `origin` (logical,
    /// relative to the output).
    pub fn elements<R>(
        &self,
        renderer: &mut R,
        origin: Point<i32, Logical>,
        scale: f64,
        alpha: f32,
    ) -> Vec<MemoryRenderBufferRenderElement<R>>
    where
        R: ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        self.pieces
            .iter()
            .filter_map(|piece| {
                let loc =
                    Point::<i32, Logical>::from((origin.x + piece.area.x, origin.y + piece.area.y))
                        .to_f64()
                        .to_physical(scale);
                stretched(
                    renderer,
                    loc,
                    &piece.buffer,
                    piece.pixels,
                    Size::from((piece.area.w, piece.area.h)),
                    alpha,
                )
            })
            .collect()
    }
}

/// Element showing a whole scale-1 buffer of `pixels` stretched to a
/// logical `size`. Smithay crops to `size` unless the source rectangle is
/// given, so it is always set explicitly here.
pub fn stretched<R>(
    renderer: &mut R,
    location: Point<f64, smithay::utils::Physical>,
    buffer: &MemoryRenderBuffer,
    pixels: (i32, i32),
    size: Size<i32, Logical>,
    alpha: f32,
) -> Option<MemoryRenderBufferRenderElement<R>>
where
    R: ImportMem,
    R::TextureId: Send + Clone + 'static,
{
    let src = Rectangle::new(
        (0.0, 0.0).into(),
        (f64::from(pixels.0), f64::from(pixels.1)).into(),
    );
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        location,
        buffer,
        Some(alpha),
        Some(src),
        Some(size),
        Kind::Unspecified,
    )
    .ok()
}

/// Cheap identity of an icon pixmap for the cache key.
fn icon_id(pixmap: &Pixmap) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pixmap.data().hash(&mut h);
    h.finish()
}

/// Client area inside a decorated frame.
pub fn client_rect(frame: Rect) -> Rect {
    Rect::new(
        frame.x + metrics::BORDER,
        frame.y + metrics::TITLEBAR_HEIGHT,
        frame.w - 2 * metrics::BORDER,
        frame.h - metrics::TITLEBAR_HEIGHT - metrics::BORDER,
    )
}

/// Frame around a client area of the given size.
pub fn frame_size_for_client(w: i32, h: i32) -> (i32, i32) {
    (
        w + 2 * metrics::BORDER,
        h + metrics::TITLEBAR_HEIGHT + metrics::BORDER,
    )
}

/// What a point on a frame hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameHit {
    Button(Button),
    Titlebar,
    Border,
}

/// Hit test of a point (global logical) against a frame and its client.
pub fn hit_test(frame: Rect, client: Rect, x: f64, y: f64) -> Option<FrameHit> {
    if !frame.contains(x, y) || client.contains(x, y) {
        return None;
    }
    let lx = x - f64::from(frame.x);
    let ly = y - f64::from(frame.y);
    if ly < f64::from(metrics::TITLEBAR_HEIGHT) {
        return Some(
            titlebar::button_at(frame.w, lx, ly)
                .map(FrameHit::Button)
                .unwrap_or(FrameHit::Titlebar),
        );
    }
    Some(FrameHit::Border)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_and_frame_are_inverse() {
        let frame = Rect::new(10, 20, 400, 300);
        let client = client_rect(frame);
        assert_eq!(client, Rect::new(14, 48, 392, 268));
        assert_eq!(frame_size_for_client(client.w, client.h), (400, 300));
    }

    #[test]
    fn hit_testing() {
        let frame = Rect::new(0, 0, 400, 300);
        let client = client_rect(frame);
        assert_eq!(
            hit_test(frame, client, 10.0, 10.0),
            Some(FrameHit::Titlebar)
        );
        assert_eq!(
            hit_test(frame, client, 385.0, 10.0),
            Some(FrameHit::Button(Button::Close))
        );
        assert_eq!(hit_test(frame, client, 1.0, 100.0), Some(FrameHit::Border));
        assert_eq!(hit_test(frame, client, 100.0, 100.0), None);
        assert_eq!(hit_test(frame, client, 500.0, 100.0), None);
    }

    fn caption(active: bool) -> Caption<'static> {
        Caption {
            title: "a",
            icon: None,
            active,
            maximized: false,
        }
    }

    #[test]
    fn update_is_cached() {
        let mut text = TextRenderer::new();
        let mut deco = Decoration::default();
        let frame = Rect::new(0, 0, 300, 200);
        deco.update(&mut text, frame, 1.0, caption(true));
        assert_eq!(deco.pieces.len(), 4);
        let before = deco.key.clone();
        deco.update(&mut text, frame, 1.0, caption(true));
        assert_eq!(deco.key, before);
        deco.update(&mut text, frame, 1.0, caption(false));
        assert_ne!(deco.key, before);
    }
}

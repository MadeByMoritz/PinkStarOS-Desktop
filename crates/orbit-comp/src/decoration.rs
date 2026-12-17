// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Server side decorations: cached frame textures per window.
//!
//! The four frame pieces are painted with `orbit-kit` into CPU memory and
//! handed to Smithay as `MemoryRenderBuffer`s, which upload them once per
//! renderer and only again after a repaint. A repaint happens only when the
//! size, scale, title or state of the frame changes.

use crate::deco::text::FontSpec;
use crate::deco::text::TextRenderer;
use crate::deco::theme::{metrics, Look};
use crate::deco::titlebar::{self, Button, FrameStyle, Part};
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
    // A new buffer is uploaded as a whole when it is first drawn.
    crate::perf::note_upload(pixmap.data().len() as u64);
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

struct Piece {
    buffer: MemoryRenderBuffer,
    /// Pixels of the buffer shown, from its top-left corner.
    pixels: (i32, i32),
}

fn piece(pixmap: &Pixmap, opaque: bool) -> Piece {
    Piece {
        pixels: (pixmap.width() as i32, pixmap.height() as i32),
        buffer: pixmap_to_buffer(pixmap, opaque),
    }
}

/// The wide left title bar part, reused while the frame width changes.
struct LeftPart {
    key: (String, Option<u64>, bool, u64, Look),
    buffer: MemoryRenderBuffer,
    /// Logical width it was painted for.
    width: i32,
    /// Title room it was painted with when the title had to be shortened.
    clipped: Option<i32>,
}

/// What the title bar shows.
pub struct Caption<'a> {
    pub title: &'a str,
    pub icon: Option<&'a Pixmap>,
    pub active: bool,
    pub maximized: bool,
    pub look: Look,
}

/// Cached frame of one window.
#[derive(Default)]
pub struct Decoration {
    left: Option<LeftPart>,
    right: Option<(FrameStyle, u64, Piece)>,
    /// One row of the left and right border; stretched to the frame height.
    sides: Option<((Look, u64), Piece, Piece)>,
    /// Bottom border: left corner, one stretched column, right corner.
    bottom: Option<((Look, u64), [Piece; 3])>,
    natural: Option<(String, f32)>,
    /// How many pieces were painted so far.
    painted: u64,
    width: i32,
    scale: f64,
    pub hovered: Option<Button>,
    pub pressed: Option<Button>,
}

impl Decoration {
    /// Make sure the textures match the frame. Only parts whose look changed
    /// are painted again; a pure width change usually only crops the wide
    /// left part differently.
    pub fn update(
        &mut self,
        text: &mut TextRenderer,
        frame: Rect,
        scale: f64,
        caption: Caption<'_>,
    ) {
        let _scope = crate::perf::Scope::new(crate::perf::Part::Decoration);
        let s = scale as f32;
        let sb = scale.to_bits();
        let style = FrameStyle {
            active: caption.active,
            maximized: caption.maximized,
            hovered: self.hovered,
            pressed: self.pressed,
            look: caption.look,
        };
        let left_w = (frame.w - titlebar::RIGHT_PART).max(1);

        // Title room and whether the title must be shortened.
        let natural = match &self.natural {
            Some((title, w)) if title == caption.title => *w,
            _ => {
                let w = text.measure(caption.title, FontSpec::semibold(metrics::UI_FONT_PX));
                self.natural = Some((caption.title.to_owned(), w));
                w
            }
        };
        let room =
            left_w as f32 - titlebar::title_x(caption.icon.is_some()) - metrics::TITLE_INSET as f32;
        let clip = natural > room;
        let key = (
            caption.title.to_owned(),
            caption.icon.map(icon_id),
            caption.active,
            sb,
            caption.look,
        );
        let repaint_left = match &self.left {
            None => true,
            Some(l) => {
                l.key != key
                    || left_w > l.width
                    || (clip && l.clipped != Some(room.floor() as i32))
                    || (!clip && l.clipped.is_some())
            }
        };
        if repaint_left {
            // Without shortening, paint wider than needed so that growing
            // the window does not repaint on every step.
            let width = if clip {
                left_w
            } else {
                (left_w / 256 + 1) * 256
            };
            let cap = titlebar::Caption {
                title: caption.title,
                icon: caption.icon,
                room: Some(if clip { room } else { natural.ceil() + 2.0 }),
            };
            if let Some(p) = titlebar::paint_titlebar(text, width, s, &cap, &style, Part::Left) {
                self.painted += 1;
                self.left = Some(LeftPart {
                    key,
                    buffer: pixmap_to_buffer(&p, false),
                    width,
                    clipped: clip.then_some(room.floor() as i32),
                });
            }
        }

        let repaint_right = !matches!(&self.right, Some((st, k, _)) if *st == style && *k == sb);
        if repaint_right {
            let cap = titlebar::Caption {
                title: "",
                icon: None,
                room: None,
            };
            if let Some(p) =
                titlebar::paint_titlebar(text, titlebar::RIGHT_PART, s, &cap, &style, Part::Right)
            {
                self.painted += 1;
                self.right = Some((style.clone(), sb, piece(&p, false)));
            }
        }

        // The borders are painted once per look and stretched to the frame
        // (nine-patch), so a resize neither paints nor uploads them again.
        let border_key = (caption.look, sb);
        if !matches!(&self.sides, Some((k, _, _)) if *k == border_key) {
            if let (Some(l), Some(r)) = (
                titlebar::paint_side(1, s, caption.look, false),
                titlebar::paint_side(1, s, caption.look, true),
            ) {
                self.painted += 2;
                self.sides = Some((border_key, piece(&l, true), piece(&r, true)));
            }
        }
        if !matches!(&self.bottom, Some((k, _)) if *k == border_key) {
            if let Some([l, m, r]) = titlebar::paint_bottom_pieces(s, caption.look) {
                self.painted += 3;
                self.bottom = Some((
                    border_key,
                    [piece(&l, true), piece(&m, true), piece(&r, true)],
                ));
            }
        }
        self.width = frame.w;
        self.scale = scale;
    }

    /// The pieces placed for the current frame.
    fn pieces(&self, height: i32) -> Vec<(&MemoryRenderBuffer, (i32, i32), Rect)> {
        let t = metrics::TITLEBAR_HEIGHT;
        let b = metrics::BORDER;
        let w = self.width;
        let px = |v: i32| (f64::from(v) * self.scale).round() as i32;
        let left_w = (w - titlebar::RIGHT_PART).max(1);
        let mut out = Vec::with_capacity(7);
        if let Some(l) = &self.left {
            out.push((&l.buffer, (px(left_w), px(t)), Rect::new(0, 0, left_w, t)));
        }
        if let Some((_, _, p)) = &self.right {
            out.push((
                &p.buffer,
                p.pixels,
                Rect::new(w - titlebar::RIGHT_PART, 0, titlebar::RIGHT_PART, t),
            ));
        }
        let side_h = (height - t - b).max(0);
        if let Some((_, l, r)) = &self.sides {
            out.push((&l.buffer, l.pixels, Rect::new(0, t, b, side_h)));
            out.push((&r.buffer, r.pixels, Rect::new(w - b, t, b, side_h)));
        }
        if let Some((_, [l, m, r])) = &self.bottom {
            let y = height - b;
            out.push((&l.buffer, l.pixels, Rect::new(0, y, b, b)));
            out.push((&m.buffer, m.pixels, Rect::new(b, y, (w - 2 * b).max(0), b)));
            out.push((&r.buffer, r.pixels, Rect::new(w - b, y, b, b)));
        }
        out
    }

    /// Render elements for a frame of `height` whose origin is `origin`
    /// (logical, relative to the output).
    pub fn elements<R>(
        &self,
        renderer: &mut R,
        origin: Point<i32, Logical>,
        height: i32,
        scale: f64,
        alpha: f32,
    ) -> Vec<MemoryRenderBufferRenderElement<R>>
    where
        R: ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        self.pieces(height)
            .into_iter()
            .filter(|(_, _, area)| area.w > 0 && area.h > 0)
            .filter_map(|(buffer, pixels, area)| {
                let loc = Point::<i32, Logical>::from((origin.x + area.x, origin.y + area.y))
                    .to_f64()
                    .to_physical(scale);
                stretched(
                    renderer,
                    loc,
                    buffer,
                    pixels,
                    Size::from((area.w, area.h)),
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
            look: Look::default(),
        }
    }

    #[test]
    fn update_is_cached() {
        let mut text = TextRenderer::new();
        let mut deco = Decoration::default();
        let frame = Rect::new(0, 0, 300, 200);
        deco.update(&mut text, frame, 1.0, caption(true));
        assert_eq!(deco.pieces(200).len(), 7);
        let width = deco.left.as_ref().map(|l| l.width);
        // Growing a little keeps the wide left part.
        deco.update(&mut text, Rect::new(0, 0, 320, 200), 1.0, caption(true));
        assert_eq!(deco.left.as_ref().map(|l| l.width), width);
        deco.update(&mut text, frame, 1.0, caption(false));
        assert!(deco.left.as_ref().is_some_and(|l| !l.key.2));
    }

    #[test]
    fn resizing_paints_no_border_again() {
        let mut text = TextRenderer::new();
        let mut deco = Decoration::default();
        deco.update(&mut text, Rect::new(0, 0, 300, 200), 1.0, caption(true));
        let painted = deco.painted;
        assert_eq!(painted, 7);
        // Within the width step of the title part, so nothing is painted.
        deco.update(&mut text, Rect::new(0, 0, 320, 460), 1.0, caption(true));
        assert_eq!(deco.painted, painted);
        let after = deco.pieces(460);
        // The straight parts follow the new size.
        assert_eq!(after[2].2, Rect::new(0, 28, 4, 428));
        assert_eq!(after[5].2, Rect::new(4, 456, 312, 4));
    }
}

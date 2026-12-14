// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Single line text with the embedded Moritz Beat font.

use cosmic_text::{
    fontdb, Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics,
    Shaping, SwashCache, Weight, Wrap,
};
use tiny_skia::Pixmap;

use super::theme::Rgba;

const BEAT_REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/MoritzBeat-Regular.ttf");
const BEAT_SEMIBOLD: &[u8] = include_bytes!("../../../../assets/fonts/MoritzBeat-SemiBold.ttf");

/// Family name of the UI font.
pub const UI_FAMILY: &str = "Moritz Beat";

/// Size (logical pixels) and weight of a line of text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontSpec {
    pub weight: u16,
    pub size: f32,
}

impl FontSpec {
    pub const fn semibold(size: f32) -> Self {
        Self { weight: 600, size }
    }

    /// Height of the line box in logical pixels.
    pub fn line_height(&self) -> f32 {
        (self.size * 1.25).ceil()
    }
}

/// Owns the font database and the glyph cache. The fonts are compiled into
/// the binary so titles look the same whatever is installed.
pub struct TextRenderer {
    fonts: FontSystem,
    cache: SwashCache,
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRenderer {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        for data in [BEAT_REGULAR, BEAT_SEMIBOLD] {
            db.load_font_data(data.to_vec());
        }
        db.set_sans_serif_family(UI_FAMILY);
        Self {
            fonts: FontSystem::new_with_locale_and_db("de-DE".to_owned(), db),
            cache: SwashCache::new(),
        }
    }

    pub fn has_family(&self, name: &str) -> bool {
        self.fonts
            .db()
            .faces()
            .any(|face| face.families.iter().any(|(family, _)| family == name))
    }

    fn layout(&mut self, text: &str, font: FontSpec, max_width: Option<f32>, scale: f32) -> Buffer {
        let size = font.size * scale;
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, (size * 1.25).ceil()));
        let attrs = Attrs::new()
            .family(Family::Name(UI_FAMILY))
            .weight(Weight(font.weight));
        let mut b = buffer.borrow_with(&mut self.fonts);
        b.set_wrap(Wrap::None);
        b.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
        b.set_size(max_width.map(|w| w * scale), None);
        b.set_text(text, &attrs, Shaping::Advanced, None);
        b.shape_until_scroll(false);
        buffer
    }

    /// Width of a line of text in logical pixels.
    pub fn measure(&mut self, text: &str, font: FontSpec) -> f32 {
        self.layout(text, font, None, 1.0)
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max)
    }

    /// Draw one line; `x`, `y` is the top-left corner of the line box in
    /// logical pixels. Text wider than `max_width` ends in an ellipsis.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        max_width: f32,
        font: FontSpec,
        color: Rgba,
        scale: f32,
    ) {
        let mut buffer = self.layout(text, font, Some(max_width.max(1.0)), scale);
        let ox = (x * scale).round() as i32;
        let oy = (y * scale).round() as i32;
        let clip_right = ((x + max_width) * scale).round() as i32;
        let base = Color::rgba(color.r, color.g, color.b, color.a);
        let width = pixmap.width() as i32;
        let height = pixmap.height() as i32;
        let data = pixmap.data_mut();
        buffer.draw(&mut self.fonts, &mut self.cache, base, |gx, gy, w, h, c| {
            for py in gy..gy + h as i32 {
                for px in gx..gx + w as i32 {
                    let tx = ox + px;
                    let ty = oy + py;
                    if tx < 0 || ty < 0 || tx >= width || ty >= height || tx >= clip_right {
                        continue;
                    }
                    blend_pixel(data, (ty * width + tx) as usize, c);
                }
            }
        });
    }
}

/// Source-over blend of a straight-alpha colour onto premultiplied RGBA8.
fn blend_pixel(data: &mut [u8], index: usize, c: Color) {
    let offset = index * 4;
    let Some(dst) = data.get_mut(offset..offset + 4) else {
        return;
    };
    let sa = u32::from(c.a());
    if sa == 0 {
        return;
    }
    let inv = 255 - sa;
    let channel = |s: u8, d: u8| ((u32::from(s) * sa + u32::from(d) * inv + 127) / 255) as u8;
    dst[0] = channel(c.r(), dst[0]);
    dst[1] = channel(c.g(), dst[1]);
    dst[2] = channel(c.b(), dst[2]);
    dst[3] = ((sa * 255 + u32::from(dst[3]) * inv + 127) / 255) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deco::theme::colors;

    #[test]
    fn embedded_family_is_present() {
        assert!(TextRenderer::new().has_family(UI_FAMILY));
    }

    #[test]
    fn longer_text_is_wider() {
        let mut text = TextRenderer::new();
        let short = text.measure("foot", FontSpec::semibold(13.0));
        let long = text.measure("foot ~/projekte", FontSpec::semibold(13.0));
        assert!(short > 10.0 && long > short);
    }

    #[test]
    fn drawing_stays_inside_the_box() {
        let mut text = TextRenderer::new();
        let Some(mut pixmap) = Pixmap::new(200, 30) else {
            panic!("pixmap");
        };
        text.draw_line(
            &mut pixmap,
            "Ein sehr langer Fenstertitel, der nicht passt",
            10.0,
            5.0,
            80.0,
            FontSpec::semibold(13.0),
            colors::INK,
            1.0,
        );
        let mut inked = 0;
        for y in 0..30 {
            for x in 0..200 {
                if pixmap.pixel(x, y).map(|p| p.alpha()).unwrap_or(0) > 0 {
                    inked += 1;
                    assert!((10..90).contains(&x), "pixel outside box at {x}");
                }
            }
        }
        assert!(inked > 50);
    }
}

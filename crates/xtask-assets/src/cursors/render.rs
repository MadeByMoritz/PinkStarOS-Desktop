// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Rasterizes one manifest entry into all sizes and frames.

use std::fs;
use std::path::{Path, PathBuf};

use resvg::tiny_skia::{Pixmap, Transform};

use super::manifest::{Cursor, Manifest};
use crate::compose::{self, Shadow};
use crate::raster::Rgba;
use crate::svg::{self, Document};
use crate::{Context, Error, Result};

/// Images of one cursor at one nominal size.
pub struct SizedImages {
    pub size: u32,
    pub hotspot: (u32, u32),
    /// One pixmap for static cursors, otherwise one per frame.
    pub frames: Vec<Pixmap>,
}

/// A cursor rendered at every size of the theme.
pub struct RenderedCursor {
    pub name: String,
    pub aliases: Vec<String>,
    /// Frame time in milliseconds, 0 for static cursors.
    pub delay: u32,
    pub sizes: Vec<SizedImages>,
}

/// The SVG text of one layer, after rotations were applied.
struct Source {
    path: PathBuf,
    text: String,
}

/// Layer sources of every frame.
type Frames = Vec<Vec<Source>>;

pub struct Renderer<'a> {
    manifest: &'a Manifest,
    src_dir: PathBuf,
    shadow_color: Rgba,
    outline_luma: f32,
}

impl<'a> Renderer<'a> {
    pub fn new(manifest: &'a Manifest, src_dir: &Path) -> Result<Self> {
        let outline = manifest.outline_color()?;
        let outline_luma = compose::luma(outline);
        Ok(Self {
            manifest,
            src_dir: src_dir.to_path_buf(),
            shadow_color: manifest.shadow_color()?,
            outline_luma,
        })
    }

    pub fn render(&self, cursor: &Cursor) -> Result<RenderedCursor> {
        let theme = &self.manifest.theme;
        let frames = self.load_frames(cursor, &cursor.layers)?;
        let small_frames = match &cursor.small {
            Some(layers) => Some(self.load_frames(cursor, layers)?),
            None => None,
        };
        let hotspot = match &cursor.rotate {
            Some(rotate) => rotate_point(cursor.hotspot, rotate.center, rotate.degrees),
            None => cursor.hotspot,
        };

        let mut sizes = Vec::new();
        for &size in &theme.sizes {
            let frames = match &small_frames {
                Some(small) if size <= theme.small_max => small,
                _ => &frames,
            };
            let scale = size as f32 / theme.canvas;
            let style_sheet = self.style_sheet(scale);
            let documents = frames
                .iter()
                .map(|layers| {
                    layers
                        .iter()
                        .map(|source| self.parse(source, style_sheet.as_deref()))
                        .collect::<Result<Vec<_>>>()
                })
                .collect::<Result<Vec<_>>>()?;

            // Every layer gets its own fit, taken from the first frame and
            // kept for all frames so animations do not wobble.
            let places = match documents.first() {
                Some(first) => first
                    .iter()
                    .map(|layer| {
                        let places = compose::fit_to_grid(&[layer], size, self.outline_luma)?;
                        Ok(places.first().copied().unwrap_or_default())
                    })
                    .collect::<Result<Vec<_>>>()?,
                None => Vec::new(),
            };
            // The hotspot belongs to the bottom layer.
            let (dx, dy) = places.first().map_or((0.0, 0.0), |p| (p.tx, p.ty));
            let pixel =
                |v: f32, d: f32| ((v * scale + d + 1e-3).floor().max(0.0) as u32).min(size - 1);
            let hot = (pixel(hotspot[0], dx), pixel(hotspot[1], dy));
            let images = documents
                .iter()
                .map(|layers| {
                    let placed: Vec<_> = layers.iter().zip(places.iter().copied()).collect();
                    self.render_frame(&placed, size)
                })
                .collect::<Result<Vec<_>>>()?;
            if let Some(first) = images.first() {
                let alpha = first.pixel(hot.0, hot.1).map_or(0, |p| p.alpha());
                if alpha < 64 {
                    eprintln!(
                        "warning: hotspot of `{}` at {size} px lies on a nearly transparent pixel",
                        cursor.name
                    );
                }
            }
            sizes.push(SizedImages {
                size,
                hotspot: hot,
                frames: images,
            });
        }

        Ok(RenderedCursor {
            name: cursor.name.clone(),
            aliases: cursor.aliases.clone(),
            delay: cursor.spin.as_ref().map_or(0, |spin| spin.frame_ms),
            sizes,
        })
    }

    /// CSS that widens the contour where it would get thinner than allowed.
    fn style_sheet(&self, scale: f32) -> Option<String> {
        let outline = &self.manifest.theme.outline;
        (outline.width * scale < outline.min_px).then(|| {
            format!(
                ".{} {{ stroke-width: {} }}",
                outline.class,
                outline.min_px / scale
            )
        })
    }

    fn parse(&self, source: &Source, style_sheet: Option<&str>) -> Result<Document> {
        let document = Document::parse(&source.text, &source.path, style_sheet)?;
        let canvas = self.manifest.theme.canvas;
        if document.size() != (canvas, canvas) {
            return Err(Error::new(format!(
                "{} is not {canvas}x{canvas} units",
                source.path.display()
            )));
        }
        Ok(document)
    }

    /// Loads the layers of every frame, applying rotations to the sources.
    fn load_frames(&self, cursor: &Cursor, layers: &[String]) -> Result<Frames> {
        let mut sources = Vec::new();
        for layer in layers {
            let path = self.src_dir.join(layer);
            let text =
                fs::read_to_string(&path).context(|| format!("cannot read {}", path.display()))?;
            sources.push(Source { path, text });
        }

        // (target, center, angle) of each frame; a plain cursor has one
        // frame without rotation.
        let rotations: Vec<Option<(&str, [f32; 2], f32)>> = match (&cursor.rotate, &cursor.spin) {
            (Some(rotate), _) => vec![Some((&rotate.target, rotate.center, rotate.degrees))],
            (None, Some(spin)) => (0..spin.frames)
                .map(|n| {
                    let angle = spin.sweep * n as f32 / spin.frames as f32;
                    Some((spin.target.as_str(), spin.center, angle))
                })
                .collect(),
            (None, None) => vec![None],
        };

        let mut frames = Vec::new();
        for rotation in rotations {
            let mut layers = Vec::new();
            let mut found = false;
            for source in &sources {
                let text = match rotation {
                    Some((target, center, degrees))
                        if source.text.contains(&format!(" id=\"{target}\"")) =>
                    {
                        found = true;
                        svg::rotate_element(&source.text, target, degrees, center)
                            .context(|| source.path.display().to_string())?
                    }
                    _ => source.text.clone(),
                };
                layers.push(Source {
                    path: source.path.clone(),
                    text,
                });
            }
            if let Some((target, ..)) = rotation {
                if !found {
                    return Err(Error::new(format!(
                        "cursor `{}`: no layer has an element with id=\"{target}\"",
                        cursor.name
                    )));
                }
            }
            frames.push(layers);
        }
        Ok(frames)
    }

    /// Renders the placed layers and puts the drop shadow below.
    fn render_frame(&self, layers: &[(&Document, Transform)], size: u32) -> Result<Pixmap> {
        let theme = &self.manifest.theme;
        let scale = size as f32 / theme.canvas;
        let [dx, dy] = theme.shadow.offset;
        let shadow = Shadow {
            offset: (dx * scale, dy * scale),
            blur: theme.shadow.blur * scale,
            opacity: theme.shadow.opacity,
            color: self.shadow_color,
        };
        compose::render(layers, size, 0.0, Some(&shadow))
    }
}

/// Rotates `point` clockwise (in y-down coordinates) around `center`, the
/// same way SVG's `rotate()` does.
fn rotate_point(point: [f32; 2], center: [f32; 2], degrees: f32) -> [f32; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = (point[0] - center[0], point[1] - center[1]);
    [center[0] + x * cos - y * sin, center[1] + x * sin + y * cos]
}

#[cfg(test)]
mod tests {
    use super::rotate_point;

    #[test]
    fn rotation_matches_svg_direction() {
        // A point above the center ends up right of it after 90 degrees.
        let [x, y] = rotate_point([16.0, 6.0], [16.0, 16.0], 90.0);
        assert!((x - 26.0).abs() < 1e-4 && (y - 16.0).abs() < 1e-4);
    }
}

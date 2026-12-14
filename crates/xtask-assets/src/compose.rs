// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Rendering of layered SVG documents: fitting to the pixel grid and drop
//! shadows. Shared by cursors and icons.

use resvg::tiny_skia::{Pixmap, Transform};

use crate::raster::{self, Rgba};
use crate::svg::{self, Document};
use crate::{Error, Result};

/// Sub-pixel shifts tried per axis when fitting to the pixel grid, smallest
/// first so that ties keep the drawing where it was drawn.
const NUDGES: [f32; 8] = [0.0, 0.125, -0.125, 0.25, -0.25, 0.375, -0.375, 0.5];

/// A drop shadow in pixels of the target size.
pub struct Shadow {
    pub offset: (f32, f32),
    /// Standard deviation of the Gaussian blur.
    pub blur: f32,
    pub opacity: f32,
    pub color: Rgba,
}

/// Relative brightness of a color, 0 for black and 1 for white.
pub fn luma(color: Rgba) -> f32 {
    (0.2126 * f32::from(color.red)
        + 0.7152 * f32::from(color.green)
        + 0.0722 * f32::from(color.blue))
        / 255.0
}

/// Scales each document to `size` pixels, then shifts the group by the
/// fraction of a pixel that puts its edges onto pixel boundaries best, one
/// axis after the other. `dark_luma` is the brightness of the contour color.
pub fn fit_to_grid(layers: &[&Document], size: u32, dark_luma: f32) -> Result<Vec<Transform>> {
    let place = |dx: f32, dy: f32| -> Vec<Transform> {
        layers
            .iter()
            .map(|doc| {
                let scale = size as f32 / doc.size().0;
                Transform::from_row(scale, 0.0, 0.0, scale, dx, dy)
            })
            .collect()
    };
    let blur = |dx: f32, dy: f32| -> Result<f32> {
        let placed: Vec<_> = layers.iter().copied().zip(place(dx, dy)).collect();
        let image = svg::render(&placed, size, size)?;
        Ok(raster::edge_blur(&image, dark_luma))
    };
    let best = |score: &dyn Fn(f32) -> Result<f32>| -> Result<f32> {
        let mut best = (0.0, f32::INFINITY);
        for nudge in NUDGES {
            let value = score(nudge)?;
            // Demand a clear gain before moving away from the drawing.
            if value < best.1 * 0.98 {
                best = (nudge, value);
            }
        }
        Ok(best.0)
    };
    let dx = best(&|nudge| blur(nudge, 0.0))?;
    let dy = best(&|nudge| blur(dx, nudge))?;
    Ok(place(dx, dy))
}

/// Renders the placed layers into a `size` x `size` pixmap, adds a light
/// edge of the given strength (0 for none) and puts the shadow, if any,
/// below them.
pub fn render(
    layers: &[(&Document, Transform)],
    size: u32,
    light_edge: f32,
    shadow: Option<&Shadow>,
) -> Result<Pixmap> {
    let mut shape = svg::render(layers, size, size)?;
    if light_edge > 0.0 {
        raster::light_edge(&mut shape, light_edge);
    }
    let Some(shadow) = shadow else {
        return Ok(shape);
    };
    let (dx, dy) = shadow.offset;
    let cast: Vec<_> = layers
        .iter()
        .map(|(doc, place)| (*doc, place.post_translate(dx, dy)))
        .collect();
    let cast = svg::render(&cast, size, size)?;

    let mut alpha: Vec<f32> = cast
        .pixels()
        .iter()
        .map(|p| f32::from(p.alpha()) / 255.0)
        .collect();
    raster::gaussian_blur(&mut alpha, size as usize, size as usize, shadow.blur);

    let mut out = Pixmap::new(size, size)
        .ok_or_else(|| Error::new(format!("cannot allocate a {size}x{size} pixmap")))?;
    for (i, value) in alpha.iter().enumerate() {
        let a = (value * shadow.opacity * 255.0).round().clamp(0.0, 255.0) as u8;
        if a > 0 {
            let (x, y) = ((i as u32) % size, (i as u32) / size);
            let color = Rgba {
                alpha: a,
                ..shadow.color
            };
            raster::fill_rect(&mut out, x as i32, y as i32, 1, 1, color);
        }
    }
    raster::blit(&mut out, &shape, 0, 0, 1);
    Ok(out)
}

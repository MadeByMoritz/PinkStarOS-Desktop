// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The cursor manifest `assets/cursors/cursors.toml`.

use std::collections::HashSet;

use serde::Deserialize;

use crate::raster::Rgba;
use crate::{Context, Error, Result};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub theme: Theme,
    #[serde(rename = "cursor")]
    pub cursors: Vec<Cursor>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// Directory and display name of the theme.
    pub name: String,
    pub comment: String,
    /// Edge length of the square SVG canvas in user units.
    pub canvas: f32,
    /// Nominal cursor sizes in pixels.
    pub sizes: Vec<u32>,
    /// Sizes up to this many pixels use a cursor's `` layers.
    pub small_max: u32,
    pub outline: Outline,
    pub shadow: Shadow,
}

/// The contour around each shape: strokes of elements with `class` that
/// lie half under the fill.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    pub class: String,
    /// `#rrggbb`; used to judge how crisp a rendering is.
    pub color: String,
    /// Stroke width in canvas units as written in the sources.
    pub width: f32,
    /// At small sizes the stroke is widened to at least this many pixels,
    /// so the visible contour never gets thinner than half of it.
    pub min_px: f32,
}

/// Drop shadow the tool adds below every cursor, in canvas units.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    pub offset: [f32; 2],
    /// Standard deviation of the Gaussian blur.
    pub blur: f32,
    pub opacity: f32,
    /// `#rrggbb`
    pub color: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    /// File name of the cursor inside the theme's `cursors/` directory.
    pub name: String,
    /// SVG files in `src/`, drawn bottom to top.
    pub layers: Vec<String>,
    /// Simplified replacement for `layers` at sizes up to `small_max`, drawn
    /// on the grid of the smallest size.
    pub small: Option<Vec<String>>,
    /// Hotspot in canvas units; the pixel containing it becomes the hotspot.
    pub hotspot: [f32; 2],
    /// Static rotation of one element; the hotspot is rotated with it.
    pub rotate: Option<Rotate>,
    /// Turns the cursor into an animation that spins one element.
    pub spin: Option<Spin>,
    /// Further names that become symlinks to this cursor.
    #[serde(default)]
    pub aliases: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotate {
    /// `id` of the element to rotate.
    pub target: String,
    pub center: [f32; 2],
    /// Clockwise angle.
    pub degrees: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spin {
    /// `id` of the element to rotate.
    pub target: String,
    pub center: [f32; 2],
    /// Clockwise angle covered by one loop; frame `n` is turned by
    /// `sweep * n / frames`, so a symmetric shape loops seamlessly.
    pub sweep: f32,
    pub frames: u32,
    /// Display time of each frame in milliseconds.
    pub frame_ms: u32,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self> {
        let manifest: Self = toml::from_str(text).context(|| "invalid cursor manifest".into())?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn outline_color(&self) -> Result<Rgba> {
        Rgba::parse_hex(&self.theme.outline.color).ok_or_else(|| {
            Error::new(format!(
                "outline color `{}` is not #rrggbb",
                self.theme.outline.color
            ))
        })
    }

    pub fn shadow_color(&self) -> Result<Rgba> {
        Rgba::parse_hex(&self.theme.shadow.color).ok_or_else(|| {
            Error::new(format!(
                "shadow color `{}` is not #rrggbb",
                self.theme.shadow.color
            ))
        })
    }

    fn validate(&self) -> Result<()> {
        check_file_name(&self.theme.name)?;
        if !positive(self.theme.canvas) {
            return Err(Error::new("theme canvas must be positive"));
        }
        if self.theme.sizes.is_empty() || self.theme.sizes.iter().any(|&s| s == 0 || s > 512) {
            return Err(Error::new("theme sizes must be between 1 and 512 pixels"));
        }
        let shadow = &self.theme.shadow;
        if !(0.0..=1.0).contains(&shadow.opacity) || !non_negative(shadow.blur) {
            return Err(Error::new(
                "shadow opacity must be in 0..=1 and blur not negative",
            ));
        }
        self.shadow_color()?;
        self.outline_color()?;
        let outline = &self.theme.outline;
        let class_ok = !outline.class.is_empty()
            && outline
                .class
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !class_ok || !positive(outline.width) || !non_negative(outline.min_px) {
            return Err(Error::new(
                "outline needs a plain class name and positive widths",
            ));
        }
        if self.cursors.is_empty() {
            return Err(Error::new("the manifest lists no cursors"));
        }

        let mut names = HashSet::new();
        for cursor in &self.cursors {
            for name in std::iter::once(&cursor.name).chain(&cursor.aliases) {
                check_file_name(name)?;
                if !names.insert(name.as_str()) {
                    return Err(Error::new(format!("cursor name `{name}` is used twice")));
                }
            }
            let what = |problem: &str| Error::new(format!("cursor `{}`: {problem}", cursor.name));
            if cursor.layers.is_empty() || cursor.small.as_ref().is_some_and(Vec::is_empty) {
                return Err(what("needs at least one layer"));
            }
            if cursor
                .small
                .as_ref()
                .is_some_and(|small| small.len() != cursor.layers.len())
            {
                return Err(what("`small` needs as many layers as `layers`"));
            }
            for layer in cursor.layers.iter().chain(cursor.small.iter().flatten()) {
                check_file_name(layer)?;
            }
            let [x, y] = cursor.hotspot;
            let inside = |v: f32| (0.0..self.theme.canvas).contains(&v);
            if !inside(x) || !inside(y) {
                return Err(what("hotspot lies outside the canvas"));
            }
            if cursor.rotate.is_some() && cursor.spin.is_some() {
                return Err(what("`rotate` and `spin` cannot be combined"));
            }
            if let Some(spin) = &cursor.spin {
                if spin.frames == 0 || spin.frame_ms == 0 {
                    return Err(what("spin needs at least one frame and a frame time"));
                }
            }
        }
        Ok(())
    }
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

fn non_negative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

/// Accepts plain file names: no path separators, no hidden files.
fn check_file_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(Error::new(format!("`{name}` is not a valid file name")))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const THEME: &str = r##"
        [theme]
        name = "Test"
        comment = "test theme"
        canvas = 32
        sizes = [24, 32]
        small_max = 24
        outline = { class = "outline", color = "#7A1535", width = 2, min_px = 2 }
        shadow = { offset = [0.5, 1], blur = 1, opacity = 0.3, color = "#3A0818" }
    "##;

    fn manifest(cursors: &str) -> Result<Manifest> {
        Manifest::parse(&format!("{THEME}\n{cursors}"))
    }

    #[test]
    fn parses_cursors_with_rotation_and_spin() {
        let m = manifest(
            r#"
            [[cursor]]
            name = "default"
            layers = ["arrow.svg"]
            hotspot = [5.5, 3.5]
            aliases = ["left_ptr", "arrow"]

            [[cursor]]
            name = "wait"
            layers = ["star.svg"]
            hotspot = [16, 16]
            spin = { target = "spin", center = [16, 16], sweep = 72, frames = 18, frame_ms = 33 }

            [[cursor]]
            name = "e-resize"
            layers = ["side.svg"]
            hotspot = [16, 16]
            rotate = { target = "shape", center = [16, 16], degrees = 90 }
            "#,
        )
        .unwrap();
        assert_eq!(m.cursors.len(), 3);
        assert_eq!(m.cursors[0].aliases, ["left_ptr", "arrow"]);
        assert_eq!(m.cursors[1].spin.as_ref().unwrap().frames, 18);
        assert_eq!(m.cursors[2].rotate.as_ref().unwrap().degrees, 90.0);
        assert_eq!(m.shadow_color().unwrap(), Rgba::opaque(0x3a, 0x08, 0x18));
    }

    #[test]
    fn rejects_duplicate_names_and_bad_paths() {
        let dup = r#"
            [[cursor]]
            name = "a"
            layers = ["a.svg"]
            hotspot = [1, 1]
            aliases = ["b"]
            [[cursor]]
            name = "b"
            layers = ["b.svg"]
            hotspot = [1, 1]
        "#;
        assert!(manifest(dup).is_err());
        let path = r#"
            [[cursor]]
            name = "a"
            layers = ["../a.svg"]
            hotspot = [1, 1]
        "#;
        assert!(manifest(path).is_err());
        let hotspot = r#"
            [[cursor]]
            name = "a"
            layers = ["a.svg"]
            hotspot = [32, 1]
        "#;
        assert!(manifest(hotspot).is_err());
        let unknown = r#"
            [[cursor]]
            name = "a"
            layers = ["a.svg"]
            hotspot = [1, 1]
            colour = "pink"
        "#;
        assert!(manifest(unknown).is_err());
    }
}

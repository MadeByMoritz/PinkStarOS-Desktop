// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The icon manifest `assets/icons/icons.toml`.

use std::collections::HashSet;

use serde::Deserialize;

use crate::raster::Rgba;
use crate::{Context, Error, Result};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub theme: Theme,
    #[serde(rename = "context")]
    pub contexts: Vec<IconContext>,
    #[serde(rename = "icon")]
    pub icons: Vec<Icon>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub name: String,
    pub comment: String,
    pub inherits: String,
    /// Icon shown by theme choosers.
    pub example: String,
    /// Pixel sizes rendered as PNG.
    pub sizes: Vec<u32>,
    /// Width of the contour in pixels at each of `sizes`.
    pub outline_px: Vec<f32>,
    /// Elements with this class draw the contour; their stroke width is set
    /// from `outline_px` at every size.
    pub outline_class: String,
    /// `#rrggbb`; used to judge how crisp a rendering is.
    pub outline_color: String,
    /// Strength of the light edge drawn inside the top left of every shape
    /// at sizes up to 24 px, 0 to switch it off.
    pub small_light_edge: f32,
    /// At sizes up to 24 px, dark contours are drawn in this lighter
    /// colour so dark icons stay visible on dark backgrounds.
    pub small_outline_color: String,
    pub shadow: Shadow,
}

/// Drop shadow below the icons, in pixels at 64 px, scaled with the size.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    pub offset: [f32; 2],
    pub blur: f32,
    pub opacity: f32,
    /// `#rrggbb`
    pub color: String,
    /// Smaller sizes get `small` instead, if set.
    pub min_size: u32,
    pub small: Option<SmallShadow>,
}

/// A crisp shadow for the small sizes, in pixels.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmallShadow {
    pub offset: [f32; 2],
    pub blur: f32,
    pub opacity: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IconContext {
    /// Directory name, e.g. `places`.
    pub dir: String,
    /// `Context=` value in index.theme, e.g. `Places`.
    pub name: String,
    /// Rendered sizes; all theme sizes when missing.
    pub sizes: Option<Vec<u32>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    /// Up to four characters from the built-in font.
    pub text: String,
    /// `#rrggbb`
    pub color: String,
    /// Two characters for 24 px; the first two of `text` when missing.
    pub short: Option<String>,
    /// File family, shown as a symbol at 16 px where text would not fit.
    #[serde(default)]
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Code,
    Audio,
    Video,
    Archive,
    #[default]
    Document,
    /// No symbol: the tag is left out at 16 px.
    Plain,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Icon {
    pub name: String,
    /// `dir` of the context.
    pub context: String,
    /// Sources below `src/` without `.svg`, drawn bottom to top. For a
    /// source `a/b`, the files `a/b.16.svg` and `a/b.24.svg` take its place
    /// at sizes up to 16 and up to 24 pixels when they exist.
    pub layers: Vec<String>,
    /// A generated tag with a short text on top of the layers.
    pub label: Option<Label>,
    /// Replacement layers for 16 px, where shared building blocks would
    /// make different icons look alike.
    pub small: Option<Vec<String>>,
    #[serde(default)]
    pub aliases: Vec<String>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self> {
        let manifest: Self = toml::from_str(text).context(|| "invalid icon manifest".into())?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn context(&self, dir: &str) -> Option<&IconContext> {
        self.contexts.iter().find(|c| c.dir == dir)
    }

    /// Sizes rendered for a context.
    pub fn sizes<'a>(&'a self, context: &'a IconContext) -> &'a [u32] {
        context.sizes.as_deref().unwrap_or(&self.theme.sizes)
    }

    pub fn outline_px(&self, size: u32) -> f32 {
        let theme = &self.theme;
        theme
            .sizes
            .iter()
            .position(|&s| s == size)
            .and_then(|i| theme.outline_px.get(i).copied())
            .unwrap_or(1.0)
    }

    pub fn outline_color(&self) -> Result<Rgba> {
        hex(&self.theme.outline_color)
    }

    pub fn shadow_color(&self) -> Result<Rgba> {
        hex(&self.theme.shadow.color)
    }

    fn validate(&self) -> Result<()> {
        let theme = &self.theme;
        if theme.sizes.is_empty() || theme.sizes.iter().any(|&s| s == 0 || s > 1024) {
            return Err(Error::new("theme sizes must be between 1 and 1024 pixels"));
        }
        if theme.outline_px.len() != theme.sizes.len()
            || theme
                .outline_px
                .iter()
                .any(|&w| !(w.is_finite() && w > 0.0))
        {
            return Err(Error::new("outline_px needs one positive width per size"));
        }
        let class_ok = !theme.outline_class.is_empty()
            && theme
                .outline_class
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !class_ok {
            return Err(Error::new("outline_class must be a plain class name"));
        }
        self.outline_color()?;
        self.shadow_color()?;
        hex(&theme.small_outline_color)?;

        let mut dirs = HashSet::new();
        for context in &self.contexts {
            check_name(&context.dir)?;
            if !dirs.insert(context.dir.as_str()) {
                return Err(Error::new(format!(
                    "context `{}` is listed twice",
                    context.dir
                )));
            }
            if let Some(sizes) = &context.sizes {
                if sizes.is_empty() || sizes.iter().any(|s| !theme.sizes.contains(s)) {
                    return Err(Error::new(format!(
                        "context `{}` lists sizes the theme does not have",
                        context.dir
                    )));
                }
            }
        }

        // Names must be unique within a context; the same name may appear
        // in two contexts (e.g. system-lock-screen as app and action).
        let mut names = HashSet::new();
        for icon in &self.icons {
            let what = |problem: &str| Error::new(format!("icon `{}`: {problem}", icon.name));
            if self.context(&icon.context).is_none() {
                return Err(what("unknown context"));
            }
            for name in std::iter::once(&icon.name).chain(&icon.aliases) {
                check_name(name)?;
                if !names.insert((icon.context.as_str(), name.as_str())) {
                    return Err(what(&format!("`{name}` is used twice in its context")));
                }
            }
            if let Some(label) = &icon.label {
                if label.text.is_empty() || label.text.chars().count() > 4 {
                    return Err(what("label text needs one to four characters"));
                }
                hex(&label.color)?;
            }
            if icon.layers.is_empty() {
                return Err(what("needs at least one layer"));
            }
            for layer in icon.layers.iter().chain(icon.small.iter().flatten()) {
                let valid =
                    !layer.is_empty() && layer.split('/').all(|part| check_name(part).is_ok());
                if !valid {
                    return Err(what(&format!("`{layer}` is not a valid source path")));
                }
            }
        }
        if !self.icons.iter().any(|icon| icon.name == theme.example) {
            return Err(Error::new("the example icon is not in the manifest"));
        }
        Ok(())
    }
}

pub fn hex(text: &str) -> Result<Rgba> {
    Rgba::parse_hex(text).ok_or_else(|| Error::new(format!("color `{text}` is not #rrggbb")))
}

/// Accepts icon and directory names: ASCII letters, digits, `-`, `_`, `.`
/// and `+` (application ids like `org.gnome.Terminal`), not starting with
/// a dot.
fn check_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'));
    if valid {
        Ok(())
    } else {
        Err(Error::new(format!("`{name}` is not a valid icon name")))
    }
}

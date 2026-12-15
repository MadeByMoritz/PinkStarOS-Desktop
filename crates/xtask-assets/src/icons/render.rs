// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Rendering icons from their layer sources.

use std::fs;
use std::path::{Path, PathBuf};

use resvg::tiny_skia::Pixmap;

use super::label;
use super::manifest::{hex, Icon, Manifest};
use crate::compose::{self, Shadow};
use crate::svg::Document;
use crate::{Context, Error, Result};

/// Pixel sizes that may have their own simplified drawing, `name.<size>.svg`.
/// A size uses the smallest variant that is at least as large, or the
/// master drawing.
const VARIANTS: [u32; 4] = [16, 24, 32, 48];

/// Sizes up to this get the light edge and the lighter dark contour.
const SMALL: u32 = 24;

pub struct Renderer<'a> {
    manifest: &'a Manifest,
    src_dir: PathBuf,
    outline_luma: f32,
}

impl<'a> Renderer<'a> {
    pub fn new(manifest: &'a Manifest, src_dir: &Path) -> Result<Self> {
        Ok(Self {
            manifest,
            src_dir: src_dir.to_path_buf(),
            outline_luma: compose::luma(manifest.outline_color()?),
        })
    }

    /// The source file of a layer at a pixel size, see [`VARIANTS`].
    fn source(&self, layer: &str, size: u32) -> Result<PathBuf> {
        let variants = VARIANTS
            .iter()
            .filter(|&&variant| variant >= size)
            .map(|variant| format!(".{variant}"))
            .chain(std::iter::once(String::new()));
        variants
            .map(|variant| self.src_dir.join(format!("{layer}{variant}.svg")))
            .find(|path| path.is_file())
            .ok_or_else(|| Error::new(format!("missing source {layer}.svg")))
    }

    fn read(path: &Path) -> Result<String> {
        fs::read_to_string(path).context(|| format!("cannot read {}", path.display()))
    }

    /// Parses a source with its contour set to the width for `size`.
    fn parse(&self, path: &Path, size: u32) -> Result<Document> {
        let text = Self::read(path)?;
        let plain = Document::parse(&text, path, None)?;
        let (width, height) = plain.size();
        if width != height {
            return Err(Error::new(format!("{} is not square", path.display())));
        }
        let scale = size as f32 / width;
        let theme = &self.manifest.theme;
        let mut css = format!(
            ".{} {{ stroke-width: {} }}",
            theme.outline_class,
            self.manifest.outline_px(size) / scale
        );
        if size <= SMALL {
            css.push_str(&format!(
                " .{}[stroke=\"#0B0B0F\"] {{ stroke: {} }}",
                theme.outline_class, theme.small_outline_color
            ));
        }
        Document::parse(&text, path, Some(&css))
    }

    pub fn render(&self, icon: &Icon, size: u32) -> Result<Pixmap> {
        let layers = match &icon.small {
            Some(small) if size <= 16 => small,
            _ => &icon.layers,
        };
        let mut documents = layers
            .iter()
            .map(|layer| self.parse(&self.source(layer, size)?, size))
            .collect::<Result<Vec<_>>>()
            .context(|| format!("icon `{}`", icon.name))?;
        if let Some(spec) = &icon.label {
            let text = label::svg(
                &spec.text,
                spec.short.as_deref(),
                hex(&spec.color)?,
                spec.kind,
                size,
            )?;
            documents.push(Document::parse(&text, Path::new(&icon.name), None)?);
        }
        let layers: Vec<&Document> = documents.iter().collect();
        // Large sizes gain nothing from grid fitting but cost the most.
        let places = if size <= 48 {
            compose::fit_to_grid(&layers, size, self.outline_luma)?
        } else {
            layers
                .iter()
                .map(|doc| {
                    let scale = size as f32 / doc.size().0;
                    resvg::tiny_skia::Transform::from_scale(scale, scale)
                })
                .collect()
        };
        let placed: Vec<_> = layers.into_iter().zip(places).collect();

        let theme = &self.manifest.theme;
        let spec = &theme.shadow;
        let color = self.manifest.shadow_color()?;
        let shadow = if size >= spec.min_size {
            let scale = size as f32 / 64.0;
            Some(Shadow {
                offset: (spec.offset[0] * scale, spec.offset[1] * scale),
                blur: spec.blur * scale,
                opacity: spec.opacity,
                color,
            })
        } else {
            spec.small.as_ref().map(|small| Shadow {
                offset: (small.offset[0], small.offset[1]),
                blur: small.blur,
                opacity: small.opacity,
                color,
            })
        };
        let light_edge = if size <= SMALL {
            theme.small_light_edge
        } else {
            0.0
        };
        compose::render(&placed, size, light_edge, shadow.as_ref())
    }

    /// One self-contained SVG of the full-size layers, for `scalable/`.
    pub fn scalable(&self, icon: &Icon) -> Result<String> {
        let mut canvas = None;
        let mut body = String::new();
        for (index, layer) in icon.layers.iter().enumerate() {
            let path = self.src_dir.join(format!("{layer}.svg"));
            let text = Self::read(&path)?;
            let size = Document::parse(&text, &path, None)?.size().0;
            let canvas = *canvas.get_or_insert(size);
            body.push_str(
                &nest(&text, &format!("l{index}-"), canvas)
                    .context(|| format!("{}", path.display()))?,
            );
        }
        let canvas = canvas.unwrap_or(64.0);
        if let Some(spec) = &icon.label {
            let text = label::svg(
                &spec.text,
                spec.short.as_deref(),
                hex(&spec.color)?,
                spec.kind,
                256,
            )?;
            body.push_str(&nest(&text, "label-", canvas)?);
        }
        let svg = format!(
            "<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->\n\
             <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{canvas}\" height=\"{canvas}\" \
             viewBox=\"0 0 {canvas} {canvas}\">\n{body}</svg>\n"
        );
        Document::parse(&svg, Path::new(&icon.name), None)?;
        Ok(svg)
    }
}

/// Turns a standalone SVG into an element nested in a `canvas`-sized
/// parent: comments go, ids and their references get `prefix`, and the
/// root is stretched over the parent.
fn nest(text: &str, prefix: &str, canvas: f32) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find("-->")
            .ok_or_else(|| Error::new("unclosed comment"))?;
        rest = &rest[start + end + 3..];
    }
    out.push_str(rest);
    let out = out
        .replace("id=\"", &format!("id=\"{prefix}"))
        .replace("url(#", &format!("url(#{prefix}"))
        .replace("href=\"#", &format!("href=\"#{prefix}"));

    let root = out
        .find("<svg")
        .ok_or_else(|| Error::new("no <svg> root"))?;
    let root_end = root
        + out[root..]
            .find('>')
            .ok_or_else(|| Error::new("unclosed <svg> tag"))?;
    let mut tag = out[root..root_end].to_string();
    for attribute in ["width", "height"] {
        tag = set_attribute(&tag, attribute, &canvas.to_string())?;
    }
    Ok(format!("{tag}{}", &out[root_end..]).trim().to_string() + "\n")
}

fn set_attribute(tag: &str, name: &str, value: &str) -> Result<String> {
    let needle = format!(" {name}=\"");
    let start = tag
        .find(&needle)
        .ok_or_else(|| Error::new(format!("root has no {name}")))?
        + needle.len();
    let end = start
        + tag[start..]
            .find('"')
            .ok_or_else(|| Error::new(format!("unclosed {name}")))?;
    Ok(format!("{}{value}{}", &tag[..start], &tag[end..]))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::nest;

    #[test]
    fn nest_prefixes_ids_and_stretches_root() {
        let svg = "<!-- head -->\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" \
                   height=\"16\" viewBox=\"0 0 16 16\"><defs><linearGradient id=\"g\"/></defs>\
                   <use href=\"#s\" fill=\"url(#g)\"/></svg>";
        let out = nest(svg, "l1-", 64.0).unwrap();
        assert!(!out.contains("head"));
        assert!(out.contains("width=\"64\" height=\"64\" viewBox=\"0 0 16 16\""));
        assert!(out.contains("id=\"l1-g\""));
        assert!(out.contains("href=\"#l1-s\" fill=\"url(#l1-g)\""));
    }
}

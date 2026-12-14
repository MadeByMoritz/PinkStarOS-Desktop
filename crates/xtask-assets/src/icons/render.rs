// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Rendering icons from their layer sources.

use std::fs;
use std::path::{Path, PathBuf};

use resvg::tiny_skia::Pixmap;

use super::manifest::{Icon, Manifest};
use crate::compose::{self, Shadow};
use crate::svg::Document;
use crate::{Context, Error, Result};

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

    /// The source file of a layer at a pixel size: the `.16` or `.24`
    /// variant when the size is small enough and the variant exists.
    fn source(&self, layer: &str, size: u32) -> Result<PathBuf> {
        let variants: &[&str] = match size {
            0..=16 => &[".16", ".24", ""],
            17..=24 => &[".24", ""],
            _ => &[""],
        };
        variants
            .iter()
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
        let css = format!(
            ".{} {{ stroke-width: {} }}",
            self.manifest.theme.outline_class,
            self.manifest.outline_px(size) / scale
        );
        Document::parse(&text, path, Some(&css))
    }

    pub fn render(&self, icon: &Icon, size: u32) -> Result<Pixmap> {
        let documents = icon
            .layers
            .iter()
            .map(|layer| self.parse(&self.source(layer, size)?, size))
            .collect::<Result<Vec<_>>>()
            .context(|| format!("icon `{}`", icon.name))?;
        let layers: Vec<&Document> = documents.iter().collect();
        let places = compose::fit_to_grid(&layers, size, self.outline_luma)?;
        let placed: Vec<_> = layers.into_iter().zip(places).collect();

        let theme = &self.manifest.theme;
        let shadow = (size >= theme.shadow.min_size)
            .then(|| -> Result<Shadow> {
                let scale = size as f32 / 64.0;
                Ok(Shadow {
                    offset: (
                        theme.shadow.offset[0] * scale,
                        theme.shadow.offset[1] * scale,
                    ),
                    blur: theme.shadow.blur * scale,
                    opacity: theme.shadow.opacity,
                    color: self.manifest.shadow_color()?,
                })
            })
            .transpose()?;
        compose::render(&placed, size, shadow.as_ref())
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

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Loading and rasterizing SVG sources.

use std::path::Path;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use crate::{Context, Error, Result};

/// A parsed SVG document ready for rendering.
pub struct Document {
    tree: usvg::Tree,
}

impl Document {
    /// Parses SVG source text; `origin` names the source in error messages.
    /// The optional CSS overrides attributes of the document.
    pub fn parse(text: &str, origin: &Path, style_sheet: Option<&str>) -> Result<Self> {
        let options = usvg::Options {
            style_sheet: style_sheet.map(str::to_owned),
            ..usvg::Options::default()
        };
        let tree = usvg::Tree::from_str(text, &options, &usvg::Resolvers::default())
            .context(|| format!("cannot parse {}", origin.display()))?;
        Ok(Self { tree })
    }

    /// Width and height of the document's canvas in user units.
    pub fn size(&self) -> (f32, f32) {
        let size = self.tree.size();
        (size.width(), size.height())
    }
}

/// Renders the documents on top of each other into a transparent
/// `width` x `height` pixmap. The transform maps document units to pixels.
pub fn render(
    documents: &[Document],
    width: u32,
    height: u32,
    transform: Transform,
) -> Result<Pixmap> {
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| Error::new(format!("cannot allocate a {width}x{height} pixmap")))?;
    for document in documents {
        resvg::render(&document.tree, transform, &mut pixmap.as_mut());
    }
    Ok(pixmap)
}

/// Returns `source` with `transform="rotate(degrees cx cy)"` added to the
/// element whose `id` is `id`. The element must exist exactly once and must
/// not carry a transform of its own.
pub fn rotate_element(source: &str, id: &str, degrees: f32, center: [f32; 2]) -> Result<String> {
    let needle = format!(" id=\"{id}\"");
    let mut matches = source.match_indices(&needle);
    let (at, _) = matches
        .next()
        .ok_or_else(|| Error::new(format!("no element with id=\"{id}\"")))?;
    if matches.next().is_some() {
        return Err(Error::new(format!(
            "more than one element with id=\"{id}\""
        )));
    }
    let tag_start = source[..at]
        .rfind('<')
        .ok_or_else(|| Error::new(format!("id=\"{id}\" is not inside a tag")))?;
    let tag_end = source[at..]
        .find('>')
        .map(|end| at + end)
        .ok_or_else(|| Error::new(format!("tag with id=\"{id}\" is not closed")))?;
    if source[tag_start..tag_end].contains(" transform=") {
        return Err(Error::new(format!(
            "element with id=\"{id}\" already has a transform"
        )));
    }
    let insert_at = at + needle.len();
    let [cx, cy] = center;
    Ok(format!(
        "{} transform=\"rotate({degrees} {cx} {cy})\"{}",
        &source[..insert_at],
        &source[insert_at..]
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn rotate_inserts_transform_after_id() {
        let svg = r#"<svg><path id="shape" d="M0,0"/><path id="shape2"/></svg>"#;
        let out = rotate_element(svg, "shape", 90.0, [16.0, 16.0]).unwrap();
        assert_eq!(
            out,
            r#"<svg><path id="shape" transform="rotate(90 16 16)" d="M0,0"/><path id="shape2"/></svg>"#
        );
    }

    #[test]
    fn rotate_rejects_missing_duplicate_and_transformed() {
        assert!(rotate_element("<g id=\"a\"/>", "b", 1.0, [0.0, 0.0]).is_err());
        assert!(rotate_element("<g id=\"a\"/><g id=\"a\"/>", "a", 1.0, [0.0, 0.0]).is_err());
        let transformed = "<g transform=\"scale(2)\" id=\"a\"/>";
        assert!(rotate_element(transformed, "a", 1.0, [0.0, 0.0]).is_err());
    }

    #[test]
    fn style_sheet_overrides_stroke_width() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8">
            <line class="outline" x1="4" y1="0" x2="4" y2="8" stroke="#000" stroke-width="2"/></svg>"##;
        let thin = Document::parse(svg, Path::new("test.svg"), None).unwrap();
        let css = ".outline { stroke-width: 6 }";
        let wide = Document::parse(svg, Path::new("test.svg"), Some(css)).unwrap();
        let alpha = |doc| {
            render(&[doc], 8, 8, Transform::identity())
                .unwrap()
                .pixel(1, 4)
                .unwrap()
                .alpha()
        };
        assert_eq!(alpha(thin), 0);
        assert_eq!(alpha(wide), 255);
    }

    #[test]
    fn rotated_element_renders_rotated() {
        // A bar in the top half; rotated by 180 degrees it covers the bottom.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">
            <rect id="bar" x="0" y="0" width="4" height="2" fill="#fff"/></svg>"##;
        let rotated = rotate_element(svg, "bar", 180.0, [2.0, 2.0]).unwrap();
        let doc = Document::parse(&rotated, Path::new("test.svg"), None).unwrap();
        assert_eq!(doc.size(), (4.0, 4.0));
        let pixmap = render(&[doc], 4, 4, Transform::identity()).unwrap();
        assert_eq!(pixmap.pixel(1, 0).unwrap().alpha(), 0);
        assert_eq!(pixmap.pixel(1, 3).unwrap().alpha(), 255);
    }
}

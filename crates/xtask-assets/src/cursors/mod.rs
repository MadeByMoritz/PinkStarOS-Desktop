// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `cursors`: builds the Xcursor theme from `assets/cursors/`.

mod manifest;
mod preview;
mod render;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use manifest::Manifest;
use render::{RenderedCursor, Renderer};

use crate::xcursor::{self, Image};
use crate::{Context, Result};

/// Builds `dist/cursors/<theme>/` and returns its path.
pub fn build(root: &Path, with_preview: bool) -> Result<PathBuf> {
    let assets = root.join("assets/cursors");
    let manifest_path = assets.join("cursors.toml");
    let text = fs::read_to_string(&manifest_path)
        .context(|| format!("cannot read {}", manifest_path.display()))?;
    let manifest = Manifest::parse(&text).context(|| manifest_path.display().to_string())?;

    let renderer = Renderer::new(&manifest, &assets.join("src"))?;
    let cursors = manifest
        .cursors
        .iter()
        .map(|cursor| renderer.render(cursor))
        .collect::<Result<Vec<_>>>()?;

    let out = root.join("dist/cursors");
    let theme_dir = out.join(&manifest.theme.name);
    write_theme(&manifest, &cursors, &theme_dir)?;
    let links: usize = cursors.iter().map(|c| c.aliases.len()).sum();
    println!(
        "wrote {} cursors and {links} aliases to {}",
        cursors.len(),
        theme_dir.display()
    );

    if with_preview {
        let sheet = out.join("preview.png");
        let frames = out.join("preview-frames.png");
        preview::contact_sheet(&cursors, &sheet)?;
        preview::frame_sheet(&cursors, &frames)?;
        println!("wrote {} and {}", sheet.display(), frames.display());
    }
    Ok(theme_dir)
}

fn write_theme(manifest: &Manifest, cursors: &[RenderedCursor], theme_dir: &Path) -> Result<()> {
    if theme_dir.exists() {
        fs::remove_dir_all(theme_dir)
            .context(|| format!("cannot remove {}", theme_dir.display()))?;
    }
    let cursor_dir = theme_dir.join("cursors");
    fs::create_dir_all(&cursor_dir)
        .context(|| format!("cannot create {}", cursor_dir.display()))?;

    let index = format!(
        "[Icon Theme]\nName={}\nComment={}\n",
        manifest.theme.name, manifest.theme.comment
    );
    let index_path = theme_dir.join("index.theme");
    fs::write(&index_path, index).context(|| format!("cannot write {}", index_path.display()))?;

    for cursor in cursors {
        let data = encode(cursor)?;
        let path = cursor_dir.join(&cursor.name);
        fs::write(&path, data).context(|| format!("cannot write {}", path.display()))?;

        for alias in &cursor.aliases {
            let link = cursor_dir.join(alias);
            symlink(&cursor.name, &link).context(|| format!("cannot create {}", link.display()))?;
        }
    }
    Ok(())
}

/// Encodes all sizes and frames of a cursor as one Xcursor file.
fn encode(cursor: &RenderedCursor) -> Result<Vec<u8>> {
    let images: Vec<Image> = cursor
        .sizes
        .iter()
        .flat_map(|sized| {
            sized.frames.iter().map(move |frame| Image {
                nominal_size: sized.size,
                width: frame.width(),
                height: frame.height(),
                xhot: sized.hotspot.0,
                yhot: sized.hotspot.1,
                delay: cursor.delay,
                pixels: frame
                    .pixels()
                    .iter()
                    .map(|p| xcursor::argb(p.red(), p.green(), p.blue(), p.alpha()))
                    .collect(),
            })
        })
        .collect();
    xcursor::encode(&images).context(|| format!("cursor `{}`", cursor.name))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Renders cursors from the real manifest and reads the files back with
    /// the independent `xcursor` crate, the parser wayland-rs uses.
    #[test]
    fn foreign_parser_reads_rendered_cursors() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/cursors");
        let text = fs::read_to_string(assets.join("cursors.toml")).unwrap();
        let manifest = Manifest::parse(&text).unwrap();
        let renderer = Renderer::new(&manifest, &assets.join("src")).unwrap();

        for name in ["default", "wait", "ns-resize"] {
            let entry = manifest.cursors.iter().find(|c| c.name == name).unwrap();
            let cursor = renderer.render(entry).unwrap();
            let parsed = ::xcursor::parser::parse_xcursor(&encode(&cursor).unwrap()).unwrap();

            let frames = entry.spin.as_ref().map_or(1, |spin| spin.frames as usize);
            assert_eq!(parsed.len(), manifest.theme.sizes.len() * frames, "{name}");
            let mut parsed = parsed.iter();
            for sized in &cursor.sizes {
                assert_eq!(sized.frames.len(), frames);
                for frame in &sized.frames {
                    let image = parsed.next().unwrap();
                    assert_eq!(image.size, sized.size);
                    assert_eq!((image.width, image.height), (sized.size, sized.size));
                    assert_eq!((image.xhot, image.yhot), sized.hotspot);
                    assert_eq!(image.delay, cursor.delay);
                    let ours: Vec<u8> = frame
                        .pixels()
                        .iter()
                        .flat_map(|p| [p.blue(), p.green(), p.red(), p.alpha()])
                        .collect();
                    assert_eq!(image.pixels_rgba, ours);
                }
            }
        }
    }
}

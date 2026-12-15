// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `icons`: builds the freedesktop icon theme from `assets/icons/`.

mod label;
mod lookup;
mod manifest;
mod render;
mod spec;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use resvg::tiny_skia::Pixmap;

use manifest::Manifest;
use render::Renderer;

use crate::sheet::{self, Item};
use crate::svg::{self, Document};
use crate::{raster, Context, Error, Result};

/// Sizes shown 1:1 in the contact sheets; the smallest is also enlarged.
const SHEET_SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];
const LARGE_SIZE: u32 = 128;
const ZOOM: u32 = 3;
const AVATAR_SIZE: u32 = 256;

/// Builds `dist/icons/<theme>/` and returns its path.
pub fn build(root: &Path, with_preview: bool) -> Result<PathBuf> {
    let assets = root.join("assets/icons");
    let manifest_path = assets.join("icons.toml");
    let text = fs::read_to_string(&manifest_path)
        .context(|| format!("cannot read {}", manifest_path.display()))?;
    let manifest = Manifest::parse(&text).context(|| manifest_path.display().to_string())?;
    let renderer = Renderer::new(&manifest, &assets.join("src"))?;

    let out = root.join("dist/icons");
    let theme_dir = out.join(&manifest.theme.name);
    if theme_dir.exists() {
        fs::remove_dir_all(&theme_dir)
            .context(|| format!("cannot remove {}", theme_dir.display()))?;
    }

    // Every (icon, size) image shown in the contact sheets. Icons are
    // rendered on all cores; each thread takes every n-th icon.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let render_icon = |index: usize| -> Result<Vec<(usize, u32, Pixmap)>> {
        let icon = &manifest.icons[index];
        let context = manifest
            .context(&icon.context)
            .ok_or_else(|| Error::new(format!("icon `{}` has no context", icon.name)))?;
        let mut shown = Vec::new();
        for &size in manifest.sizes(context) {
            let image = renderer.render(icon, size)?;
            let dir = theme_dir.join(format!("{size}x{size}/{}", context.dir));
            write_with_aliases(&dir, &icon.name, &icon.aliases, "png", |path| {
                raster::write_png(&image, path)
            })?;
            if with_preview && (SHEET_SIZES.contains(&size) || size == LARGE_SIZE) {
                shown.push((index, size, image));
            }
        }
        let scalable = renderer.scalable(icon)?;
        let dir = theme_dir.join(format!("scalable/{}", context.dir));
        write_with_aliases(&dir, &icon.name, &icon.aliases, "svg", |path| {
            fs::write(path, &scalable).context(|| format!("cannot write {}", path.display()))
        })?;
        Ok(shown)
    };
    let mut rendered: Vec<(usize, u32, Pixmap)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                let render_icon = &render_icon;
                let count = manifest.icons.len();
                scope.spawn(move || -> Result<Vec<(usize, u32, Pixmap)>> {
                    let mut out = Vec::new();
                    for index in (worker..count).step_by(threads) {
                        out.extend(render_icon(index)?);
                    }
                    Ok(out)
                })
            })
            .collect();
        let mut all = Vec::new();
        for worker in workers {
            let part = worker
                .join()
                .map_err(|_| Error::new("an icon render thread panicked"))??;
            all.extend(part);
        }
        Ok::<_, Error>(all)
    })?;
    rendered.sort_by_key(|(index, size, _)| (*index, *size));

    let index_path = theme_dir.join("index.theme");
    fs::write(&index_path, lookup::index_theme(&manifest))
        .context(|| format!("cannot write {}", index_path.display()))?;
    for (file, _) in lookup::files(&manifest) {
        if !theme_dir.join(&file).exists() {
            return Err(Error::new(format!("{file} was not written")));
        }
    }
    let missing = spec::missing(&manifest);
    println!(
        "naming spec: {} of {} names covered",
        spec::NAMES.len() - missing.len(),
        spec::NAMES.len()
    );
    if !missing.is_empty() {
        println!("missing: {}", missing.join(" "));
    }
    let aliases: usize = manifest.icons.iter().map(|i| i.aliases.len()).sum();
    println!(
        "wrote {} icons and {aliases} aliases to {}",
        manifest.icons.len(),
        theme_dir.display()
    );

    let avatars = render_avatars(&assets.join("avatars"), &out.join("avatars"))?;
    if with_preview {
        write_sheets(&manifest, &rendered, &avatars, &out)?;
        println!("wrote contact sheets to {}", out.display());
    }
    lookup::verify(&lookup::Theme::load(&theme_dir)?, &manifest)
        .context(|| format!("checking {}", theme_dir.display()))?;
    Ok(theme_dir)
}

/// Writes `<name>.<ext>` with `write` and links every alias to it.
fn write_with_aliases(
    dir: &Path,
    name: &str,
    aliases: &[String],
    ext: &str,
    write: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    fs::create_dir_all(dir).context(|| format!("cannot create {}", dir.display()))?;
    let file = format!("{name}.{ext}");
    write(&dir.join(&file))?;
    for alias in aliases {
        let link = dir.join(format!("{alias}.{ext}"));
        symlink(&file, &link).context(|| format!("cannot create {}", link.display()))?;
    }
    Ok(())
}

/// Renders every `avatars/*.svg` as a 256 px PNG into `out`.
fn render_avatars(src: &Path, out: &Path) -> Result<Vec<Pixmap>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(src)
        .context(|| format!("cannot read {}", src.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "svg"))
        .collect();
    paths.sort();
    if out.exists() {
        fs::remove_dir_all(out).context(|| format!("cannot remove {}", out.display()))?;
    }
    fs::create_dir_all(out).context(|| format!("cannot create {}", out.display()))?;
    let mut images = Vec::new();
    for path in paths {
        let text =
            fs::read_to_string(&path).context(|| format!("cannot read {}", path.display()))?;
        let document = Document::parse(&text, &path, None)?;
        let scale = AVATAR_SIZE as f32 / document.size().0;
        let place = resvg::tiny_skia::Transform::from_scale(scale, scale);
        let image = svg::render(&[(&document, place)], AVATAR_SIZE, AVATAR_SIZE)?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("avatar");
        raster::write_png(&image, &out.join(format!("{name}.png")))?;
        images.push(image);
    }
    Ok(images)
}

/// One sheet per context at the small sizes, one at 128 px, and one with
/// the avatars.
fn write_sheets(
    manifest: &Manifest,
    rendered: &[(usize, u32, Pixmap)],
    avatars: &[Pixmap],
    out: &Path,
) -> Result<()> {
    for context in &manifest.contexts {
        let indices: Vec<usize> = manifest
            .icons
            .iter()
            .enumerate()
            .filter(|(_, icon)| icon.context == context.dir)
            .map(|(index, _)| index)
            .collect();
        if indices.is_empty() {
            continue;
        }
        let images_of = |index: usize| {
            rendered
                .iter()
                .filter(move |(i, _, _)| *i == index)
                .map(|(_, size, image)| (*size, image))
        };
        let tiles: Vec<Vec<Item<'_>>> = indices
            .iter()
            .map(|&index| {
                let mut items: Vec<Item<'_>> = images_of(index)
                    .filter(|(size, _)| SHEET_SIZES.contains(size))
                    .map(|(_, image)| Item::new(image))
                    .collect();
                if let Some((_, image)) = images_of(index).min_by_key(|(size, _)| *size) {
                    items.push(Item {
                        zoom: ZOOM,
                        ..Item::new(image)
                    });
                }
                items
            })
            .collect();
        let path = out.join(format!("preview-{}.png", context.dir));
        raster::write_png(&sheet::grid(&tiles, 3)?, &path)?;

        let large: Vec<Vec<Item<'_>>> = indices
            .iter()
            .map(|&index| {
                images_of(index)
                    .filter(|(size, _)| *size == LARGE_SIZE)
                    .map(|(_, image)| Item::new(image))
                    .collect()
            })
            .filter(|items: &Vec<Item<'_>>| !items.is_empty())
            .collect();
        if !large.is_empty() {
            let path = out.join(format!("preview-{}-{LARGE_SIZE}.png", context.dir));
            raster::write_png(&sheet::grid(&large, 6)?, &path)?;
        }
    }
    let tiles: Vec<Vec<Item<'_>>> = avatars.iter().map(|a| vec![Item::new(a)]).collect();
    if !tiles.is_empty() {
        raster::write_png(&sheet::grid(&tiles, 4)?, &out.join("preview-avatars.png"))?;
    }
    Ok(())
}

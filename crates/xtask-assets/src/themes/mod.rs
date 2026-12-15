// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `themes`: builds the GTK 3, GTK 4 and Kvantum (Qt) themes from the kit
//! theme and the sources in `assets/themes/`.

mod kvantum;
mod spec;
mod template;
mod tokens;

use std::fs;
use std::path::{Path, PathBuf};

use pinkstar_kit::theme::Theme;

use crate::{Context, Result};
use spec::Spec;

/// Templates and where their output goes inside the theme directory.
const PAGES: [(&str, &[&str]); 5] = [
    ("index.theme.in", &["index.theme"]),
    (
        "gtk-3.0/gtk.css.in",
        &["gtk-3.0/gtk.css", "gtk-3.0/gtk-dark.css"],
    ),
    (
        "gtk-4.0/gtk.css.in",
        &["gtk-4.0/gtk.css", "gtk-4.0/gtk-dark.css"],
    ),
    ("gtk-4.0/libadwaita.css.in", &["gtk-4.0/libadwaita.css"]),
    ("kvantum/kvconfig.in", &["Kvantum/{name}.kvconfig"]),
];

/// Writes the theme to `dist/themes/<name>/` and returns that directory.
pub fn build(root: &Path) -> Result<PathBuf> {
    let src = root.join("assets/themes");
    let spec = Spec::load(&src.join("tokens.toml"))?;
    let theme = Theme::default();
    let tokens = tokens::collect(&theme, &spec);
    let out = root.join("dist/themes").join(&spec.theme.name);
    if out.exists() {
        fs::remove_dir_all(&out).context(|| format!("cannot remove {}", out.display()))?;
    }
    for (page, targets) in PAGES {
        let path = src.join(page);
        let text =
            fs::read_to_string(&path).context(|| format!("cannot read {}", path.display()))?;
        let dir = path.parent().unwrap_or(&src);
        let rendered = template::render(&text, &tokens, dir, page)?;
        for target in targets {
            write(
                &out.join(target.replace("{name}", &spec.theme.name)),
                &rendered,
            )?;
        }
    }
    // Indicator images (check marks, arrows, grips) shared by both GTKs.
    let asset_dir = src.join("assets");
    let mut assets: Vec<PathBuf> = fs::read_dir(&asset_dir)
        .context(|| format!("cannot read {}", asset_dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".svg.in"))
        .collect();
    assets.sort();
    for path in &assets {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().trim_end_matches(".in").to_owned())
            .unwrap_or_default();
        let text =
            fs::read_to_string(path).context(|| format!("cannot read {}", path.display()))?;
        let rendered = template::render(&text, &tokens, &asset_dir, &name)?;
        for gtk in ["gtk-3.0", "gtk-4.0"] {
            write(&out.join(gtk).join("assets").join(&name), &rendered)?;
        }
    }
    let svg = kvantum::svg(&theme, &spec)
        .map_err(|e| crate::Error::new(format!("Kvantum image: {e}")))?;
    write(&out.join(format!("Kvantum/{0}.svg", spec.theme.name)), &svg)?;
    println!("wrote {}", out.display());
    Ok(out)
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).context(|| format!("cannot create {}", dir.display()))?;
    }
    fs::write(path, text).context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Building into a scratch copy of the sources proves every template
    /// renders without unknown tokens and every SVG parses.
    #[test]
    fn repository_sources_render() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let scratch = std::env::temp_dir().join(format!("pinkstar-themes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&scratch);
        let copied = copy_dir(&repo.join("assets/themes"), &scratch.join("assets/themes"));
        assert!(copied.is_ok(), "{copied:?}");
        let out = build(&scratch);
        let Ok(out) = out else {
            panic!("{out:?}");
        };
        for file in [
            "index.theme",
            "gtk-3.0/gtk.css",
            "gtk-3.0/gtk-dark.css",
            "gtk-4.0/gtk.css",
            "gtk-4.0/libadwaita.css",
            "Kvantum/PinkStarOS.kvconfig",
            "Kvantum/PinkStarOS.svg",
        ] {
            let text = fs::read_to_string(out.join(file)).unwrap_or_default();
            assert!(!text.is_empty(), "{file}");
            assert!(!text.contains("{{"), "{file}");
        }
        for gtk in ["gtk-3.0", "gtk-4.0"] {
            let dir = out.join(gtk).join("assets");
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let text = fs::read_to_string(entry.path()).unwrap_or_default();
                let doc = crate::svg::Document::parse(&text, &entry.path(), None);
                assert!(doc.is_ok(), "{}", entry.path().display());
            }
        }
        let _ = fs::remove_dir_all(&scratch);
    }

    fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy_dir(&entry.path(), &target)?;
            } else {
                fs::copy(entry.path(), &target)?;
            }
        }
        Ok(())
    }
}

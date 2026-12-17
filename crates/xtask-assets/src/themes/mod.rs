// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `themes`: builds the GTK 3, GTK 4 and Kvantum (Qt) themes from the kit
//! theme and the sources in `assets/themes/`.

mod kvantum;
mod spec;
mod template;
mod tokens;

use std::fs;
use std::path::{Path, PathBuf};

use orbit_kit::theme::{Theme, Tone};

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

/// Writes the theme to `dist/themes/<name>/` and its black variant to
/// `dist/themes/<name>-OLED/`; returns the first directory.
pub fn build(root: &Path) -> Result<PathBuf> {
    let spec = Spec::load(&root.join("assets/themes/tokens.toml"))?;
    build_tone(root, &spec.in_tone(Tone::Oled), Tone::Oled)?;
    build_tone(root, &spec, Tone::Classic)
}

fn build_tone(root: &Path, spec: &Spec, tone: Tone) -> Result<PathBuf> {
    let src = root.join("assets/themes");
    let theme = Theme::in_tone(tone);
    let tokens = tokens::collect(&theme, spec);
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
    let svg =
        kvantum::svg(&theme, spec).map_err(|e| crate::Error::new(format!("Kvantum image: {e}")))?;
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
        let scratch = std::env::temp_dir().join(format!("orbit-themes-{}", std::process::id()));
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
            let oled = scratch
                .join("dist/themes/PinkStarOS-OLED")
                .join(file.replace("Kvantum/PinkStarOS.", "Kvantum/PinkStarOS-OLED."));
            let black = fs::read_to_string(oled).unwrap_or_default();
            assert!(!black.is_empty() && black != text, "{file}");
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

#[cfg(test)]
mod packaging_tests {
    use super::template::Value;
    use super::*;

    fn text(tokens: &template::Tokens, name: &str) -> String {
        match tokens.get(name) {
            Some(Value::Text(t)) => t.clone(),
            other => panic!("{name}: {other:?}"),
        }
    }

    fn read(rel: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(rel);
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The session files in packaging/themes repeat names and fonts; they
    /// must say exactly what the theme tokens say.
    #[test]
    fn packaging_matches_the_tokens() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let spec = Spec::load(&root.join("assets/themes/tokens.toml"));
        let Ok(spec) = spec else {
            panic!("{spec:?}");
        };
        let t = tokens::collect(&Theme::default(), &spec);
        let name = text(&t, "theme-name");
        let font = text(&t, "font-name");
        let mono = text(&t, "mono-name");
        let cursor = text(&t, "cursor-theme");
        let size = text(&t, "cursor-size");
        for ini in [
            "packaging/themes/gtk-3.0/settings.ini",
            "packaging/themes/gtk-4.0/settings.ini",
        ] {
            let s = read(ini);
            for line in [
                format!("gtk-theme-name={name}"),
                format!("gtk-icon-theme-name={}", text(&t, "icon-theme")),
                format!("gtk-cursor-theme-name={cursor}"),
                format!("gtk-cursor-theme-size={size}"),
                format!("gtk-font-name={font}"),
            ] {
                assert!(s.lines().any(|l| l == line), "{ini}: {line}");
            }
        }
        let o = read("packaging/themes/90_pinkstaros-theme.gschema.override");
        for line in [
            format!("gtk-theme='{name}'"),
            format!("icon-theme='{}'", text(&t, "icon-theme")),
            format!("cursor-theme='{cursor}'"),
            format!("cursor-size={size}"),
            format!("font-name='{font}'"),
            format!("monospace-font-name='{mono}'"),
            "color-scheme='prefer-dark'".to_owned(),
        ] {
            assert!(o.lines().any(|l| l == line), "override: {line}");
        }
        assert!(read("packaging/themes/Kvantum/kvantum.kvconfig")
            .lines()
            .any(|l| l == format!("theme={name}")));
        let env = read("packaging/themes/60-pinkstaros-theme.conf");
        assert!(env.lines().any(|l| l == format!("XCURSOR_THEME={cursor}")));
        assert!(env.lines().any(|l| l == format!("XCURSOR_SIZE={size}")));
        assert!(read("packaging/themes/user-gtk-4.0.css").contains(&format!(
            "file:///usr/share/themes/{name}/gtk-4.0/libadwaita.css"
        )));
    }

    /// Every file below packaging/themes has a line in install.list.
    #[test]
    fn install_list_is_complete() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/themes");
        let list = read("packaging/themes/install.list");
        let sources: Vec<&str> = list
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        let mut files = Vec::new();
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            for entry in fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().is_some_and(|n| n != "install.list") {
                    files.push(p);
                }
            }
        }
        assert!(!files.is_empty());
        for f in files {
            let Ok(inner) = f.strip_prefix(&dir) else {
                panic!("{} lies outside packaging/themes", f.display());
            };
            let rel = format!("packaging/themes/{}", inner.display());
            assert!(sources.contains(&rel.as_str()), "{rel} not in install.list");
        }
        assert!(sources.contains(&"dist/themes/PinkStarOS/"));
    }
}

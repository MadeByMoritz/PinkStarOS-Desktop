// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Moving settings out of an old `compositor.toml` into the shared files.
//!
//! Up to version 1, `compositor.toml` held the keyboard, pointer, animation
//! and background settings. They now live in `input.toml`, `desktop.toml`
//! and `background.toml` of `pinkstar-settings`, which the panel and the
//! settings app read too. The move happens once, at start or reload of the
//! user's own file:
//!
//! 1. Values are written to a shared file only if that file does not exist
//!    yet; an existing shared file is newer and wins.
//! 2. The old file is kept as `compositor.toml.v1` (or `.v0`).
//! 3. The moved sections are cut out of the text, so comments, order and
//!    every other value stay exactly as the user wrote them. The result must
//!    parse to the same configuration, otherwise nothing is rewritten and
//!    the old values keep applying from memory.

use std::path::{Path, PathBuf};

use pinkstar_settings::atomic::write_atomic;
use pinkstar_settings::{BackgroundSettings, DesktopSettings, InputSettings, Store};

use crate::config::{parse, Config, Legacy, CURRENT_VERSION};

/// Sections of older versions that no longer belong in `compositor.toml`.
const MOVED: &[&str] = &["input", "animations", "background", "keyboard"];

/// Name of a section header line such as `[keys]` or `[[output]]`.
fn header_name(line: &str) -> Option<&str> {
    let t = line.trim();
    if !t.starts_with('[') {
        return None;
    }
    let inner = t.trim_start_matches('[');
    let end = inner.find(']')?;
    Some(inner[..end].trim())
}

fn is_content(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && !t.starts_with('#')
}

/// The version of a document text, 0 if it has none.
fn text_version(text: &str) -> Option<i64> {
    let doc = toml::from_str::<toml::Table>(text).ok()?;
    match doc.get("version") {
        None => Some(0),
        Some(v) => v.as_integer(),
    }
}

/// Spell out `scale = 1.0` in every `[[output]]` entry that has no scale:
/// up to version 2 that was the meaning of a missing scale, since version 3
/// it means "after the pixel density".
fn pin_output_scales(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        out.push(lines[i].to_owned());
        if header_name(lines[i]) != Some("output") || !lines[i].trim().starts_with("[[") {
            i += 1;
            continue;
        }
        let end = (i + 1..lines.len())
            .find(|j| header_name(lines[*j]).is_some())
            .unwrap_or(lines.len());
        let key = |line: &str| line.split('=').next().map(str::trim).map(str::to_owned);
        let has_scale =
            (i + 1..end).any(|j| is_content(lines[j]) && key(lines[j]).as_deref() == Some("scale"));
        // After the last value, so comments leading to the next section stay
        // with that section.
        let last = (i + 1..end).rev().find(|j| is_content(lines[*j]));
        for (j, line) in lines.iter().enumerate().take(end).skip(i + 1) {
            out.push((*line).to_owned());
            if !has_scale && Some(j) == last {
                let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
                out.push(format!("{indent}scale = 1.0"));
            }
        }
        if !has_scale && last.is_none() {
            out.push("scale = 1.0".into());
        }
        i = end;
    }
    let mut result = out.join("\n");
    result.push('\n');
    result
}

/// Cut the moved sections out of `text`, spell out what changed its
/// meaning and set `version` to the current one. Comments that follow the
/// last value of a removed section belong to the next one and stay.
pub fn rewrite(text: &str) -> String {
    let pinned;
    let text = if text_version(text).is_some_and(|v| v < 3) {
        pinned = pin_output_scales(text);
        pinned.as_str()
    } else {
        text
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut keep = vec![true; lines.len()];
    let headers: Vec<usize> = (0..lines.len())
        .filter(|i| header_name(lines[*i]).is_some())
        .collect();
    let mut top_gaps = None;
    let first_header = headers.first().copied().unwrap_or(lines.len());
    for (i, line) in lines.iter().enumerate().take(first_header) {
        let key = line.split('=').next().map(str::trim);
        if is_content(line) && key == Some("gaps") {
            top_gaps = line.split_once('=').map(|(_, v)| v.trim().to_owned());
            keep[i] = false;
        }
    }
    for (n, start) in headers.iter().enumerate() {
        let Some(name) = header_name(lines[*start]) else {
            continue;
        };
        if !MOVED.contains(&name) {
            continue;
        }
        let end = headers.get(n + 1).copied().unwrap_or(lines.len());
        let last = (*start..end)
            .rev()
            .find(|i| is_content(lines[*i]))
            .unwrap_or(*start);
        for k in keep.iter_mut().take(last + 1).skip(*start) {
            *k = false;
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut version_done = false;
    for (i, line) in lines.iter().enumerate() {
        if !keep[i] {
            continue;
        }
        let is_version = i < first_header
            && is_content(line)
            && line.split('=').next().map(str::trim) == Some("version");
        if is_version {
            out.push(format!("version = {CURRENT_VERSION}"));
            version_done = true;
            continue;
        }
        if header_name(line).is_some() && !version_done {
            out.push(format!("version = {CURRENT_VERSION}"));
            out.push(String::new());
            version_done = true;
        }
        // A blank line after a blank line is what the cut leaves behind.
        if line.trim().is_empty() && out.last().is_some_and(|l| l.trim().is_empty()) {
            continue;
        }
        out.push((*line).to_owned());
    }
    if !version_done {
        out.push(format!("version = {CURRENT_VERSION}"));
    }
    if let Some(gaps) = top_gaps {
        let layout = out.iter().position(|l| header_name(l) == Some("layout"));
        match layout {
            Some(at) => {
                let has_gaps = out[at + 1..]
                    .iter()
                    .take_while(|l| header_name(l).is_none())
                    .any(|l| is_content(l) && l.split('=').next().map(str::trim) == Some("gaps"));
                if !has_gaps {
                    out.insert(at + 1, format!("gaps = {gaps}"));
                }
            }
            None => {
                out.push(String::new());
                out.push("[layout]".into());
                out.push(format!("gaps = {gaps}"));
            }
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let mut result = out.join("\n");
    result.push('\n');
    result
}

/// Where the old file is kept.
pub fn backup_path(path: &Path, version: i64) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(format!(".v{version}"));
    path.with_file_name(name)
}

fn same_without_legacy(a: &Config, b: &Config) -> bool {
    let mut a = a.clone();
    a.legacy = Legacy::default();
    let mut b = b.clone();
    b.legacy = Legacy::default();
    a == b
}

/// Write the legacy values into the shared files that do not exist yet.
fn write_shared(store: &Store, legacy: &Legacy, notes: &mut Vec<String>) -> Result<(), String> {
    if let Some(input) = &legacy.input {
        let path = store.path::<InputSettings>();
        if path.exists() {
            if store.load::<InputSettings>().value != *input {
                notes.push(
                    "input.toml already exists and wins over [input] of compositor.toml".into(),
                );
            }
        } else {
            store
                .save(input)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            notes.push("[input] moved to input.toml".into());
        }
    }
    if let Some(enabled) = legacy.animations {
        let path = store.path::<DesktopSettings>();
        let current = store.load::<DesktopSettings>().value;
        if current.appearance.animations != enabled {
            if path.exists() {
                notes.push(
                    "desktop.toml already exists and wins over [animations] of compositor.toml"
                        .into(),
                );
            } else {
                let mut desktop = current;
                desktop.appearance.animations = enabled;
                store
                    .save(&desktop)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                notes.push("[animations] moved to desktop.toml".into());
            }
        }
    }
    if let Some(section) = &legacy.background {
        let path = store.path::<BackgroundSettings>();
        if path.exists() {
            notes.push(
                "background.toml already exists and wins over [background] of compositor.toml"
                    .into(),
            );
        } else {
            // Written as the version 0 format, which pinkstar-settings
            // migrates itself (a set image means a fixed picture).
            let mut doc = toml::Table::new();
            doc.insert("background".into(), section.clone().into());
            let text = toml::to_string(&doc).map_err(|e| e.to_string())?;
            write_atomic(&path, text.as_bytes())
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            notes.push("[background] moved to background.toml".into());
        }
    }
    Ok(())
}

/// Migrate the user's `compositor.toml` at `path` if it is older than the
/// current version. Returns notes for the log; errors leave the file alone.
pub fn migrate_file(path: &Path, store: &Store) -> Result<Vec<String>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(Vec::new());
    };
    let Some(version) = text_version(&text) else {
        // Broken or with a mangled version: nothing safe to rewrite.
        return Ok(Vec::new());
    };
    if version >= CURRENT_VERSION {
        return Ok(Vec::new());
    }
    let (old, _) = parse(&text);
    let mut notes = Vec::new();
    write_shared(store, &old.legacy, &mut notes)?;
    let new_text = rewrite(&text);
    let (new, _) = parse(&new_text);
    if !same_without_legacy(&old, &new) || !new.legacy.is_empty() {
        return Err("rewriting compositor.toml would change it; left as it is".into());
    }
    let backup = backup_path(path, version);
    if !backup.exists() {
        write_atomic(&backup, text.as_bytes())
            .map_err(|e| format!("cannot keep {}: {e}", backup.display()))?;
    }
    write_atomic(path, new_text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    notes.push(format!(
        "compositor.toml migrated from version {version} to {CURRENT_VERSION}, old file kept as {}",
        backup.display()
    ));
    Ok(notes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_FILE;

    /// The version 1 file as the first releases wrote it, with own values.
    const V1: &str = r#"# PinkStarOS: Einstellungen des Compositors

version = 1

[input]
# Tastaturbelegung nach XKB, z. B. "de", "us", "de(nodeadkeys)".
keyboard_layout = "de,us"
keyboard_variant = "nodeadkeys"
keyboard_model = ""
keyboard_options = "caps:escape"
repeat_delay = 300
repeat_rate = 40
tap_to_click = false
natural_scroll = true
pointer_speed = 0.5

[cursor]
theme = ""
size = 32

[layout]
gaps = 4

[animations]
# Kurze Übergänge.
enabled = false

[background]
image = ""
directory = ""

[terminal]
command = ["foot"]
opacity = 0.80
app_ids = ["foot"]

# Ausgaben (Monitore).
# [[output]]
# name = "eDP-1"

[keys]
# Taste = Aktion.
"Super+Return" = "spawn alacritty"
"Super+q" = "none"
"#;

    fn temp_store(name: &str) -> (PathBuf, Store) {
        let dir =
            std::env::temp_dir().join(format!("pinkstar-migrate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (dir.clone(), Store::new(dir))
    }

    #[test]
    fn rewrite_keeps_everything_else() {
        let out = rewrite(V1);
        assert!(!out.contains("[input]"));
        assert!(!out.contains("[animations]"));
        assert!(!out.contains("[background]"));
        assert!(!out.contains("keyboard_layout"));
        assert!(out.contains("version = 3\n"));
        assert!(out.contains("# Ausgaben (Monitore).\n# [[output]]"));
        assert!(out.contains("\"Super+Return\" = \"spawn alacritty\""));
        assert!(out.contains("[cursor]\ntheme = \"\"\nsize = 32"));
        assert!(!out.contains("\n\n\n"), "{out}");
        let (old, _) = parse(V1);
        let (new, warnings) = parse(&out);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(same_without_legacy(&old, &new));
        assert_eq!(new.terminal.opacity, 0.80);
        assert_eq!(new.cursor.size, 32);
    }

    #[test]
    fn rewrite_of_version_zero_keeps_gaps() {
        let out =
            rewrite("gaps = 12\n[keyboard]\nlayout = \"us\"\n[keys]\n\"Super+x\" = \"close\"\n");
        let (config, warnings) = parse(&out);
        assert!(warnings.is_empty(), "{warnings:?}\n{out}");
        assert_eq!(config.layout.gaps, 12);
        assert!(out.starts_with("version = 3\n"), "{out}");
    }

    #[test]
    fn legacy_values_are_translated() {
        let (config, warnings) = parse(V1);
        assert!(warnings.is_empty(), "{warnings:?}");
        let input = config.legacy.input.unwrap();
        assert_eq!(
            input.keyboard.layouts,
            vec!["de".to_owned(), "us".to_owned()]
        );
        assert_eq!(input.keyboard.variants, vec!["nodeadkeys".to_owned()]);
        assert_eq!(input.keyboard.options, "caps:escape");
        assert_eq!(input.keyboard.repeat_delay, 300);
        assert_eq!(input.keyboard.repeat_rate, 40);
        assert!(!input.pointer.tap_to_click);
        assert!(input.pointer.natural_scroll);
        assert_eq!(input.pointer.speed, 0.5);
        assert_eq!(config.legacy.animations, Some(false));
        assert_eq!(config.legacy.background, None);
    }

    #[test]
    fn migration_moves_values_and_keeps_a_backup() {
        let (dir, store) = temp_store("move");
        let path = dir.join("compositor.toml");
        std::fs::write(&path, V1).unwrap();
        let notes = migrate_file(&path, &store).unwrap();
        assert!(notes.iter().any(|n| n.contains("input.toml")), "{notes:?}");
        let input = store.load::<InputSettings>().value;
        assert_eq!(input.keyboard.repeat_rate, 40);
        assert!(input.pointer.natural_scroll);
        assert!(!store.load::<DesktopSettings>().value.appearance.animations);
        assert_eq!(
            std::fs::read_to_string(dir.join("compositor.toml.v1")).unwrap(),
            V1
        );
        let text = std::fs::read_to_string(&path).unwrap();
        let (config, warnings) = parse(&text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(config.legacy.is_empty());
        assert_eq!(config.terminal.opacity, 0.80);
        // A second run has nothing left to do.
        assert!(migrate_file(&path, &store).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_shared_files_win() {
        let (dir, store) = temp_store("wins");
        let mut input = InputSettings::default();
        input.keyboard.layouts = vec!["fr".into()];
        store.save(&input).unwrap();
        let path = dir.join("compositor.toml");
        std::fs::write(&path, V1).unwrap();
        let notes = migrate_file(&path, &store).unwrap();
        assert!(notes.iter().any(|n| n.contains("wins")), "{notes:?}");
        assert_eq!(store.load::<InputSettings>().value, input);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn background_moves_when_set() {
        let (dir, store) = temp_store("bg");
        let path = dir.join("compositor.toml");
        std::fs::write(
            &path,
            "version = 1\n[background]\nimage = \"/x.jpg\"\ndirectory = \"\"\n",
        )
        .unwrap();
        migrate_file(&path, &store).unwrap();
        let bg = store.load::<BackgroundSettings>().value.background;
        assert_eq!(bg.image, "/x.jpg");
        assert_eq!(bg.mode, pinkstar_settings::background::Mode::Image);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_file_needs_no_migration() {
        assert_eq!(text_version(DEFAULT_FILE), Some(CURRENT_VERSION));
        assert_eq!(rewrite(DEFAULT_FILE), DEFAULT_FILE);
    }

    #[test]
    fn version_two_outputs_keep_their_scale_of_one() {
        let v2 = "version = 2\n\n[layout]\ngaps = 4\n\n# Links\n[[output]]\n  name = \"DP-1\"\n  x = 0\n\n\
                  # Rechts, mit eigener Skalierung\n[[output]]\nname = \"DP-2\"\nscale = 1.5\n\n\
                  [[output]]\nname = \"DP-3\"\n# Tasten\n[keys]\n\"Super+q\" = \"close\"\n";
        let out = rewrite(v2);
        assert!(out.starts_with("version = 3\n"), "{out}");
        assert!(
            out.contains("  name = \"DP-1\"\n  x = 0\n  scale = 1.0\n\n# Rechts"),
            "{out}"
        );
        assert!(
            out.contains("name = \"DP-3\"\nscale = 1.0\n# Tasten\n[keys]"),
            "{out}"
        );
        assert_eq!(out.matches("scale = ").count(), 3, "{out}");
        let (old, _) = parse(v2);
        let (new, warnings) = parse(&out);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(old, new);
        let scales: Vec<_> = new.outputs.iter().map(|o| o.scale).collect();
        assert_eq!(scales, vec![Some(1.0), Some(1.5), Some(1.0)]);
        // A current file is not touched: a missing scale stays missing.
        let v3 = "version = 3\n[[output]]\nname = \"DP-1\"\n";
        assert_eq!(rewrite(v3), v3);

        let (dir, store) = temp_store("outputs-v2");
        let path = dir.join("compositor.toml");
        std::fs::write(&path, v2).unwrap();
        let notes = migrate_file(&path, &store).unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), out);
        assert_eq!(std::fs::read_to_string(backup_path(&path, 2)).unwrap(), v2);
        // A second run finds nothing to do.
        assert!(migrate_file(&path, &store).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}

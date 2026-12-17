// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Hands the look of the desktop on to programs of other makers: GTK reads
//! it from GSettings and, for libadwaita, from a style sheet of the user,
//! Qt from the configuration of Kvantum. Files and values somebody set by
//! hand are left alone.

use std::path::Path;
use std::process::{Command, Stdio};

use orbit_settings::{DesktopSettings, ThemeChoice};
use orbit_xdg::BaseDirs;
use tracing::{debug, warn};

const INTERFACE: &str = "org.gnome.desktop.interface";
const A11Y: &str = "org.gnome.desktop.a11y.interface";
/// First line of a Kvantum configuration written here.
const MARK: &str = "; written by Orbit";

/// What other programs get to know.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    theme: ThemeChoice,
    font_scale: f64,
    animations: bool,
    contrast: bool,
    cursor_size: u32,
}

impl Look {
    pub fn new(desktop: &DesktopSettings, cursor_size: u32) -> Self {
        Self {
            theme: desktop.appearance.theme,
            font_scale: desktop.appearance.font_scale,
            animations: desktop.appearance.animations,
            contrast: desktop.accessibility.high_contrast,
            cursor_size,
        }
    }

    /// Schema, key and value of GSettings.
    fn values(&self) -> [(&'static str, &'static str, String); 4] {
        [
            (
                INTERFACE,
                "text-scaling-factor",
                format!("{:?}", self.font_scale),
            ),
            (INTERFACE, "enable-animations", self.animations.to_string()),
            (INTERFACE, "cursor-size", self.cursor_size.to_string()),
            (A11Y, "high-contrast", self.contrast.to_string()),
        ]
    }
}

fn gsettings(args: &[&str]) -> Option<String> {
    let out = Command::new("gsettings")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn set(schema: &str, key: &str, value: &str) {
    let now = gsettings(&["get", schema, key]);
    if now.is_some_and(|n| n != value) && gsettings(&["set", schema, key, value]).is_none() {
        debug!(schema, key, "not set");
    }
}

/// Whether a GTK theme is one of ours, so that it may be changed.
fn ours(theme: &str) -> bool {
    [ThemeChoice::Classic, ThemeChoice::Oled]
        .iter()
        .any(|t| t.toolkit_name() == theme.trim_matches('\''))
}

/// The style sheet with the import of the wanted theme; `None` if nothing
/// is to be changed or it is not ours.
fn style_sheet(text: &str, theme: ThemeChoice) -> Option<String> {
    let import = |t: ThemeChoice| {
        format!(
            "/usr/share/themes/{}/gtk-4.0/libadwaita.css",
            t.toolkit_name()
        )
    };
    let wanted = import(theme);
    let old = [ThemeChoice::Classic, ThemeChoice::Oled]
        .map(import)
        .into_iter()
        .find(|i| text.contains(i.as_str()))?;
    (old != wanted).then(|| text.replace(&old, &wanted))
}

/// What the Kvantum configuration of the user has to become: the new text,
/// or `Some(None)` to go back to that of the system.
fn kvantum(now: Option<&str>, theme: ThemeChoice) -> Option<Option<String>> {
    if now.is_some_and(|n| !n.starts_with(MARK)) {
        return None;
    }
    let wanted = (theme != ThemeChoice::Classic)
        .then(|| format!("{MARK}\n[General]\ntheme={}\n", theme.toolkit_name()));
    (now != wanted.as_deref()).then_some(wanted)
}

fn write(path: &Path, text: &str) {
    if let Err(e) = orbit_settings::atomic::write_atomic(path, text.as_bytes()) {
        warn!(path = %path.display(), "not written: {e}");
    }
}

fn apply(look: &Look) {
    for (schema, key, value) in look.values() {
        set(schema, key, &value);
    }
    if gsettings(&["get", INTERFACE, "gtk-theme"]).is_some_and(|t| ours(&t)) {
        let name = format!("'{}'", look.theme.toolkit_name());
        set(INTERFACE, "gtk-theme", &name);
    }
    let base = BaseDirs::from_process();
    let css = base.config_home.join("gtk-4.0/gtk.css");
    let text = std::fs::read_to_string(&css).unwrap_or_default();
    if let Some(text) = style_sheet(&text, look.theme) {
        write(&css, &text);
    }
    let file = base.config_home.join("Kvantum/kvantum.kvconfig");
    let text = std::fs::read_to_string(&file).ok();
    match kvantum(text.as_deref(), look.theme) {
        Some(Some(text)) => write(&file, &text),
        Some(None) => {
            let _ = std::fs::remove_file(&file);
        }
        None => {}
    }
}

/// Tells the other programs; on a thread, because GSettings is slow.
pub fn tell(look: Look) {
    let spawned = std::thread::Builder::new()
        .name("toolkits".into())
        .spawn(move || apply(&look));
    if let Err(e) = spawned {
        warn!("other programs keep their look: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_style_sheet_is_changed() {
        let classic =
            "@import url(\"file:///usr/share/themes/PinkStarOS/gtk-4.0/libadwaita.css\");\n";
        let oled = style_sheet(classic, ThemeChoice::Oled).unwrap_or_default();
        assert!(oled.contains("/PinkStarOS-OLED/gtk-4.0/"));
        assert_eq!(
            style_sheet(&oled, ThemeChoice::Classic).as_deref(),
            Some(classic)
        );
        assert_eq!(style_sheet(classic, ThemeChoice::Classic), None);
        assert_eq!(
            style_sheet("window { color: red }", ThemeChoice::Oled),
            None
        );
    }

    #[test]
    fn kvantum_goes_back_to_the_system() {
        let Some(Some(oled)) = kvantum(None, ThemeChoice::Oled) else {
            panic!("nothing written");
        };
        assert!(oled.contains("theme=PinkStarOS-OLED"));
        assert_eq!(kvantum(Some(&oled), ThemeChoice::Oled), None);
        assert_eq!(kvantum(Some(&oled), ThemeChoice::Classic), Some(None));
        assert_eq!(kvantum(None, ThemeChoice::Classic), None);
        let own = "[General]\ntheme=KvArc\n";
        assert_eq!(kvantum(Some(own), ThemeChoice::Oled), None);
    }

    #[test]
    fn themes_of_others_stay() {
        assert!(ours("'PinkStarOS'") && ours("PinkStarOS-OLED"));
        assert!(!ours("'Adwaita'"));
    }
}

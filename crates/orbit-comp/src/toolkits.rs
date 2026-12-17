// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Hands the look of the desktop on to programs of other makers: GTK reads
//! it from GSettings and, for libadwaita, from a style sheet of the user,
//! Qt from the configuration of Kvantum. Files and values somebody set by
//! hand are left alone.

use std::path::Path;
use std::process::{Command, Stdio};

use orbit_settings::proxy::address;
use orbit_settings::{DesktopSettings, Proxy, ProxyMode, ThemeChoice};
use orbit_xdg::BaseDirs;
use tracing::{debug, warn};

const INTERFACE: &str = "org.gnome.desktop.interface";
const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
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
    double_click_ms: u32,
}

impl Look {
    pub fn new(desktop: &DesktopSettings, cursor_size: u32, double_click_ms: u32) -> Self {
        Self {
            theme: desktop.appearance.theme,
            font_scale: desktop.appearance.font_scale,
            animations: desktop.appearance.animations,
            contrast: desktop.accessibility.high_contrast,
            cursor_size,
            double_click_ms,
        }
    }

    /// Schema, key and value of GSettings.
    fn values(&self) -> [(&'static str, &'static str, String); 5] {
        [
            (
                INTERFACE,
                "text-scaling-factor",
                format!("{:?}", self.font_scale),
            ),
            (INTERFACE, "enable-animations", self.animations.to_string()),
            (INTERFACE, "cursor-size", self.cursor_size.to_string()),
            (MOUSE, "double-click", self.double_click_ms.to_string()),
            (A11Y, "high-contrast", self.contrast.to_string()),
        ]
    }
}

/// The GSettings of a proxy: schema, key and value.
fn proxy_values(proxy: &Proxy) -> Vec<(String, &'static str, String)> {
    let schema = |part: &str| format!("org.gnome.system.proxy{part}");
    let quoted = |text: &str| format!("'{}'", text.replace(['\'', '\\'], ""));
    let mut list = Vec::new();
    for (part, server) in [
        (".http", &proxy.server),
        (".https", &proxy.server),
        (".socks", &proxy.socks),
    ] {
        let (host, port) = address(server).unwrap_or_default();
        list.push((schema(part), "host", quoted(host)));
        list.push((schema(part), "port", port.to_string()));
    }
    let except: Vec<String> = proxy.except.iter().map(|e| quoted(e)).collect();
    let except = if except.is_empty() {
        "@as []".to_owned()
    } else {
        format!("[{}]", except.join(", "))
    };
    list.push((schema(""), "ignore-hosts", except));
    list.push((schema(""), "autoconfig-url", quoted(&proxy.script)));
    let mode = match proxy.mode {
        ProxyMode::Off => "'none'",
        ProxyMode::Manual => "'manual'",
        ProxyMode::Script => "'auto'",
    };
    // Last, so that nothing uses a half changed proxy.
    list.push((schema(""), "mode", mode.to_owned()));
    list
}

/// Tells the other programs about the proxy.
pub fn tell_proxy(proxy: Proxy) {
    run(move || {
        for (schema, key, value) in proxy_values(&proxy) {
            set(&schema, key, &value);
        }
    });
}

fn run(work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("toolkits".into())
        .spawn(work);
    if let Err(e) = spawned {
        warn!("other programs were not told: {e}");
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
    run(move || apply(&look));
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
    fn a_proxy_becomes_gsettings() {
        let proxy = Proxy {
            mode: ProxyMode::Manual,
            server: "proxy.schule.de:3128".into(),
            ..Proxy::default()
        };
        let list = proxy_values(&proxy);
        let has = |schema: &str, key: &str, value: &str| {
            list.iter()
                .any(|(s, k, v)| (s.as_str(), *k, v.as_str()) == (schema, key, value))
        };
        assert!(has(
            "org.gnome.system.proxy.https",
            "host",
            "'proxy.schule.de'"
        ));
        assert!(has("org.gnome.system.proxy.http", "port", "3128"));
        assert!(has("org.gnome.system.proxy.socks", "host", "''"));
        assert!(has(
            "org.gnome.system.proxy",
            "ignore-hosts",
            "['localhost', '127.0.0.0/8', '::1']"
        ));
        assert_eq!(list.last().map(|l| l.2.as_str()), Some("'manual'"));
    }

    #[test]
    fn themes_of_others_stay() {
        assert!(ours("'PinkStarOS'") && ours("PinkStarOS-OLED"));
        assert!(!ours("'Adwaita'"));
    }
}

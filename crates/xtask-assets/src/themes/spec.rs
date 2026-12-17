// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `assets/themes/tokens.toml`: the few values of the toolkit themes that
//! the widget kit does not define (names, the compositor's title bar).

use std::path::Path;

use orbit_kit::theme::{parse_color, Rgba, Tone};
use serde::Deserialize;

use crate::{Context, Error, Result};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub theme: Meta,
    pub titlebar: Titlebar,
    pub status: Status,
}

/// Colours for states the kit has no slot for.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub success: String,
    pub warning: String,
    pub error: String,
    pub link: String,
    pub link_visited: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub name: String,
    pub comment: String,
    pub icon_theme: String,
    pub cursor_theme: String,
    pub cursor_size: u32,
}

/// Title bar and window buttons as the compositor draws them.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Titlebar {
    pub height: u32,
    pub accent_line: u32,
    pub top: String,
    pub mid: String,
    pub bottom: String,
    pub gloss: u8,
    pub gloss_inactive: u8,
    pub text_inactive: String,
    pub button_size: u32,
    pub button_spacing: u32,
    pub button_margin: u32,
    pub button_radius: u32,
    pub button_top: String,
    pub button_mid: String,
    pub button_bottom: String,
    pub close_hot_top: String,
}

impl Spec {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).context(|| format!("cannot read {}", path.display()))?;
        Self::parse(&text).map_err(|e| Error::new(format!("{}: {e}", path.display())))
    }

    /// The same for another tone of the kit, under a name of its own.
    pub fn in_tone(&self, tone: Tone) -> Self {
        let mut spec = self.clone();
        spec.theme.name.push_str("-OLED");
        let t = &mut spec.titlebar;
        for value in [
            &mut t.top,
            &mut t.mid,
            &mut t.bottom,
            &mut t.button_top,
            &mut t.button_mid,
            &mut t.button_bottom,
        ] {
            let c = tone.shade(color(value));
            *value = format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b);
        }
        spec
    }

    pub fn parse(text: &str) -> Result<Self> {
        let spec: Spec = toml::from_str(text).context(|| "invalid theme tokens".to_owned())?;
        if spec.theme.name.is_empty() || spec.theme.name.contains(['/', ' ']) {
            return Err(Error::new(format!(
                "theme.name `{}` must be a plain directory name",
                spec.theme.name
            )));
        }
        let t = &spec.titlebar;
        for (key, value) in [
            ("titlebar.top", &t.top),
            ("titlebar.mid", &t.mid),
            ("titlebar.bottom", &t.bottom),
            ("titlebar.text_inactive", &t.text_inactive),
            ("titlebar.button_top", &t.button_top),
            ("titlebar.button_mid", &t.button_mid),
            ("titlebar.button_bottom", &t.button_bottom),
            ("titlebar.close_hot_top", &t.close_hot_top),
            ("status.success", &spec.status.success),
            ("status.warning", &spec.status.warning),
            ("status.error", &spec.status.error),
            ("status.link", &spec.status.link),
            ("status.link_visited", &spec.status.link_visited),
        ] {
            if parse_color(value).is_none() {
                return Err(Error::new(format!("{key}: `{value}` is no #RRGGBB colour")));
            }
        }
        Ok(spec)
    }
}

/// A colour that [`Spec::parse`] already validated.
pub fn color(value: &str) -> Rgba {
    parse_color(value).unwrap_or(Rgba::rgb(0, 0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_tokens_parse() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes/tokens.toml");
        let spec = Spec::load(&path);
        let Ok(spec) = spec else {
            panic!("{spec:?}");
        };
        assert_eq!(spec.theme.name, "PinkStarOS");
        assert_eq!(spec.titlebar.height, 28);
    }

    #[test]
    fn rejects_bad_values() {
        let good = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes/tokens.toml"),
        )
        .unwrap_or_default();
        assert!(Spec::parse(&good.replace("#5A5A68", "grau")).is_err());
        assert!(Spec::parse(&good.replace("name = \"PinkStarOS\"", "name = \"a/b\"")).is_err());
        assert!(Spec::parse(&format!("{good}\n[extra]\nx = 1\n")).is_err());
    }
}

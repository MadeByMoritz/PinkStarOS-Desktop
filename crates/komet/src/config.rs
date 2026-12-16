// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `~/.config/pinkstaros/komet.toml`: reading, checking, writing.
//!
//! A file that cannot be read as a whole counts as broken: the defaults
//! apply and the caller shows the warning. Values outside their range are
//! replaced one by one, each with a warning of its own.

use std::path::{Path, PathBuf};
use std::time::Duration;

use pinkstar_term::{CursorShape, Rgb, Scheme};
use serde::{Deserialize, Serialize};

/// File name inside the PinkStarOS configuration directory.
pub const FILE_NAME: &str = "komet.toml";
/// Version of the file format.
pub const VERSION: u32 = 2;
/// Font sizes that files of version 1 got written in as the default. They
/// say nothing about what the user wants.
const OLD_DEFAULT_SIZES: [f32; 2] = [11.0, 14.0];
/// Embedded default family.
pub const DEFAULT_FAMILY: &str = "Moritz Code";
/// Allowed font sizes in points.
pub const FONT_SIZE_RANGE: (f32, f32) = (6.0, 72.0);
/// Most scrollback lines accepted.
pub const MAX_SCROLLBACK: usize = 1_000_000;
/// Allowed background opacity.
pub const OPACITY_RANGE: (f32, f32) = (0.2, 1.0);

/// The file with the defaults and a comment for every value.
pub const DEFAULT_FILE: &str = include_str!("../komet.toml");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FontConfig {
    pub family: String,
    /// Size in points.
    pub size: f32,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: DEFAULT_FAMILY.into(),
            size: 15.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScrollbackConfig {
    pub lines: usize,
}

impl Default for ScrollbackConfig {
    fn default() -> Self {
        Self { lines: 10_000 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Block,
    Underline,
    Bar,
}

impl Shape {
    pub fn to_core(self) -> CursorShape {
        match self {
            Shape::Block => CursorShape::Block,
            Shape::Underline => CursorShape::Underline,
            Shape::Bar => CursorShape::Bar,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CursorConfig {
    pub shape: Shape,
    pub blink: bool,
}

impl Default for CursorConfig {
    fn default() -> Self {
        Self {
            shape: Shape::Block,
            blink: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BellConfig {
    /// Flash the window edge for a moment.
    pub visual: bool,
}

impl Default for BellConfig {
    fn default() -> Self {
        Self { visual: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowConfig {
    /// Opacity of the default background; text stays opaque.
    pub opacity: f32,
    pub scrollbar: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            scrollbar: true,
        }
    }
}

/// The prompt Komet gives the shells it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PromptStyle {
    /// `user:~$` in the colours of PinkStarOS.
    #[default]
    PinkStar,
    /// Komet changes nothing: the prompt of the distribution, on Debian
    /// `user@host:path$`. Files written while a third style "system"
    /// existed mean the same.
    #[serde(alias = "system")]
    Classic,
}

impl PromptStyle {
    pub const ALL: [PromptStyle; 2] = [PromptStyle::PinkStar, PromptStyle::Classic];

    /// Name in the settings file.
    pub fn id(self) -> &'static str {
        match self {
            PromptStyle::PinkStar => "pinkstar",
            PromptStyle::Classic => "classic",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShellConfig {
    /// `None` until the user has chosen; Komet asks once and uses the
    /// PinkStarOS prompt meanwhile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<PromptStyle>,
}

impl ShellConfig {
    pub fn style(&self) -> PromptStyle {
        self.prompt.unwrap_or_default()
    }
}

/// Colour overrides as `#rrggbb`; missing ones keep the PinkStarOS scheme.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ColorConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_foreground: Option<String>,
    /// The 16 ANSI colours, 0-7 normal and 8-15 bright; shorter lists
    /// replace only the first entries.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub palette: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub font: FontConfig,
    pub scrollback: ScrollbackConfig,
    pub cursor: CursorConfig,
    pub bell: BellConfig,
    pub window: WindowConfig,
    pub shell: ShellConfig,
    pub colors: ColorConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: VERSION,
            font: FontConfig::default(),
            scrollback: ScrollbackConfig::default(),
            cursor: CursorConfig::default(),
            bell: BellConfig::default(),
            window: WindowConfig::default(),
            shell: ShellConfig::default(),
            colors: ColorConfig::default(),
        }
    }
}

fn color(value: &Option<String>, name: &str, warnings: &mut Vec<String>) -> Option<Rgb> {
    let text = value.as_deref()?;
    let parsed = parse_color(text);
    if parsed.is_none() {
        warnings.push(format!(
            "[colors] {name} = \"{text}\" is not a colour like #rrggbb"
        ));
    }
    parsed
}

/// `#rrggbb` or `#rgb`.
pub fn parse_color(text: &str) -> Option<Rgb> {
    let hex = text.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(Rgb::hex(v)),
        3 => {
            let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
            Some(Rgb::new((r * 17) as u8, (g * 17) as u8, (b * 17) as u8))
        }
        _ => None,
    }
}

impl Config {
    /// Parses the text of the file. Always returns a usable configuration
    /// and the warnings to show.
    pub fn parse(text: &str) -> (Config, Vec<String>) {
        let mut warnings = Vec::new();
        let mut config = match toml::from_str::<Config>(text) {
            Ok(c) => c,
            Err(e) => {
                // One line is enough for a log; the position is in it.
                let message = e.to_string();
                let first = message.lines().next().unwrap_or("invalid file");
                let at = e
                    .span()
                    .map(|s| text[..s.start.min(text.len())].lines().count().max(1));
                warnings.push(match at {
                    Some(line) => format!("line {line}: {first}"),
                    None => first.to_owned(),
                });
                return (Config::default(), warnings);
            }
        };
        if config.version > VERSION {
            warnings.push(format!(
                "version = {} is newer than this program understands ({VERSION})",
                config.version
            ));
        }
        if config.version < 2 && OLD_DEFAULT_SIZES.contains(&config.font.size) {
            config.font.size = FontConfig::default().size;
        }
        config.version = VERSION;
        let size = config.font.size;
        if !size.is_finite() || !(FONT_SIZE_RANGE.0..=FONT_SIZE_RANGE.1).contains(&size) {
            warnings.push(format!(
                "[font] size = {size} is out of range 6..=72, using 15"
            ));
            config.font.size = FontConfig::default().size;
        }
        if config.font.family.trim().is_empty() {
            warnings.push("[font] family is empty, using Moritz Code".into());
            config.font.family = DEFAULT_FAMILY.into();
        }
        if config.scrollback.lines > MAX_SCROLLBACK {
            warnings.push(format!(
                "[scrollback] lines = {} is more than {MAX_SCROLLBACK}, using that",
                config.scrollback.lines
            ));
            config.scrollback.lines = MAX_SCROLLBACK;
        }
        let opacity = config.window.opacity;
        if !opacity.is_finite() || !(OPACITY_RANGE.0..=OPACITY_RANGE.1).contains(&opacity) {
            warnings.push(format!(
                "[window] opacity = {opacity} is out of range 0.2..=1.0, using 1.0"
            ));
            config.window.opacity = 1.0;
        }
        if config.colors.palette.len() > 16 {
            warnings.push("[colors] palette has more than 16 entries, ignoring the rest".into());
            config.colors.palette.truncate(16);
        }
        // Report bad colours now; `scheme` skips them silently later.
        config.scheme_with(&mut warnings);
        (config, warnings)
    }

    /// Reads the file; a missing file is the default configuration.
    pub fn load(path: &Path) -> (Config, Vec<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), Vec::new()),
            Err(e) => (Config::default(), vec![e.to_string()]),
        }
    }

    fn scheme_with(&self, warnings: &mut Vec<String>) -> Scheme {
        let mut s = Scheme::pinkstar();
        let c = &self.colors;
        if let Some(v) = color(&c.foreground, "foreground", warnings) {
            s.foreground = v;
        }
        if let Some(v) = color(&c.background, "background", warnings) {
            s.background = v;
            // Text under a block cursor follows the background unless set.
            s.cursor_text = v;
        }
        if let Some(v) = color(&c.cursor, "cursor", warnings) {
            s.cursor = v;
            s.accent = v;
        }
        if let Some(v) = color(&c.cursor_text, "cursor_text", warnings) {
            s.cursor_text = v;
        }
        if let Some(v) = color(&c.selection_background, "selection_background", warnings) {
            s.selection_background = v;
        }
        if let Some(v) = color(&c.selection_foreground, "selection_foreground", warnings) {
            s.selection_foreground = Some(v);
        }
        for (i, text) in c.palette.iter().enumerate().take(16) {
            match parse_color(text) {
                Some(v) => s.ansi[i] = v,
                None => warnings.push(format!(
                    "[colors] palette entry {i} = \"{text}\" is not a colour like #rrggbb"
                )),
            }
        }
        s
    }

    /// The colour scheme: PinkStarOS with the overrides of the file.
    pub fn scheme(&self) -> Scheme {
        self.scheme_with(&mut Vec::new())
    }

    /// The configuration of the emulation core.
    pub fn core(&self) -> pinkstar_term::Config {
        pinkstar_term::Config {
            scrollback_lines: self.scrollback.lines,
            scheme: self.scheme(),
            cursor_shape: self.cursor.shape.to_core(),
            cursor_blink: self.cursor.blink,
            blink_interval: Duration::from_millis(600),
            ..pinkstar_term::Config::default()
        }
    }

    /// The file as text: the commented default file with the values of
    /// `self` filled in, so saving from the settings dialog keeps the
    /// explanations.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let mut section = String::new();
        for line in DEFAULT_FILE.lines() {
            let trimmed = line.trim();
            if let Some(name) = trimmed.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.to_owned();
                out.push_str(line);
                out.push('\n');
                if section == "colors" {
                    self.push_colors(&mut out);
                }
                if let ("shell", Some(style)) = (section.as_str(), self.shell.prompt) {
                    out.push_str(&format!("prompt = \"{}\"\n", style.id()));
                }
                continue;
            }
            let key = trimmed.split('=').next().unwrap_or("").trim();
            let value = match (section.as_str(), key) {
                ("font", "family") => {
                    Some(toml::Value::String(self.font.family.clone()).to_string())
                }
                // Only a size of one's own is written, so that a better
                // default still arrives.
                ("font", "# size") if self.font.size != FontConfig::default().size => {
                    out.push_str(&format!("size = {}\n", format_float(self.font.size)));
                    continue;
                }
                ("scrollback", "lines") => Some(self.scrollback.lines.to_string()),
                ("cursor", "shape") => Some(
                    match self.cursor.shape {
                        Shape::Block => "\"block\"",
                        Shape::Underline => "\"underline\"",
                        Shape::Bar => "\"bar\"",
                    }
                    .to_owned(),
                ),
                ("cursor", "blink") => Some(self.cursor.blink.to_string()),
                ("bell", "visual") => Some(self.bell.visual.to_string()),
                ("window", "opacity") => Some(format_float(self.window.opacity)),
                ("window", "scrollbar") => Some(self.window.scrollbar.to_string()),
                _ => None,
            };
            match value {
                Some(v) if !trimmed.starts_with('#') => {
                    out.push_str(&format!("{key} = {v}\n"));
                }
                _ => {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        out
    }

    fn push_colors(&self, out: &mut String) {
        let c = &self.colors;
        let pairs = [
            ("foreground", &c.foreground),
            ("background", &c.background),
            ("cursor", &c.cursor),
            ("cursor_text", &c.cursor_text),
            ("selection_background", &c.selection_background),
            ("selection_foreground", &c.selection_foreground),
        ];
        for (key, value) in pairs {
            if let Some(v) = value {
                out.push_str(&format!("{key} = {}\n", toml::Value::String(v.clone())));
            }
        }
        if !c.palette.is_empty() {
            let list: Vec<String> = c
                .palette
                .iter()
                .map(|v| toml::Value::String(v.clone()).to_string())
                .collect();
            out.push_str(&format!("palette = [{}]\n", list.join(", ")));
        }
    }
}

/// A float that TOML reads back as a float (`11.0`, not `11`).
fn format_float(v: f32) -> String {
    let rounded = (f64::from(v) * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 {
        format!("{rounded:.1}")
    } else {
        format!("{rounded}")
    }
}

/// Where the file lives: `$XDG_CONFIG_HOME/pinkstaros/komet.toml`.
pub fn default_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(config.join("pinkstaros").join(FILE_NAME))
}

/// Writes the file through a temporary one, so a reader (our own live
/// reload included) never sees half of it.
pub fn save(path: &Path, config: &Config) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, config.to_text())?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn default_file_is_the_default_config() {
        let (config, warnings) = Config::parse(DEFAULT_FILE);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(config, Config::default());
        assert_eq!(config.scheme(), Scheme::pinkstar());
    }

    #[test]
    fn empty_file_is_the_default_config() {
        let (config, warnings) = Config::parse("");
        assert!(warnings.is_empty());
        assert_eq!(config, Config::default());
    }

    #[test]
    fn broken_file_falls_back_with_a_warning() {
        for text in [
            "version = ",
            "[font]\nsize = \"groß\"\n",
            "[fnot]\nsize = 3\n",
        ] {
            let (config, warnings) = Config::parse(text);
            assert_eq!(config, Config::default(), "{text}");
            assert_eq!(warnings.len(), 1, "{text}");
        }
        let (_, warnings) = Config::parse("version = 1\n[font]\nsize = \"groß\"\n");
        assert!(warnings[0].starts_with("line 3"), "{warnings:?}");
    }

    #[test]
    fn old_default_sizes_give_way_to_the_new_one() {
        let size = |text: &str| Config::parse(text).0.font.size;
        let now = FontConfig::default().size;
        assert_eq!(size("version = 1\n[font]\nsize = 11.0\n"), now);
        assert_eq!(size("version = 1\n[font]\nsize = 12.0\n"), 12.0);
        assert_eq!(size("version = 2\n[font]\nsize = 11.0\n"), 11.0);
        // Not written down either, unless it was chosen.
        let text = Config::default().to_text();
        assert!(text.contains("\n# size =") && !text.contains("\nsize ="));
    }

    #[test]
    fn out_of_range_values_are_replaced() {
        let (config, warnings) = Config::parse(
            "version = 1\n[font]\nsize = 500.0\nfamily = \" \"\n[scrollback]\nlines = 99999999\n[window]\nopacity = 0.0\n",
        );
        assert_eq!(config.font, FontConfig::default());
        assert_eq!(config.scrollback.lines, MAX_SCROLLBACK);
        assert_eq!(config.window.opacity, 1.0);
        assert_eq!(warnings.len(), 4, "{warnings:?}");
    }

    #[test]
    fn colours_override_the_scheme() {
        let (config, warnings) = Config::parse(
            "[colors]\nbackground = \"#000000\"\ncursor = \"#0f0\"\nforeground = \"rot\"\npalette = [\"#111111\", \"x\"]\n",
        );
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        let s = config.scheme();
        assert_eq!(s.background, Rgb::new(0, 0, 0));
        assert_eq!(s.cursor_text, Rgb::new(0, 0, 0));
        assert_eq!(s.cursor, Rgb::new(0, 255, 0));
        assert_eq!(s.foreground, Scheme::pinkstar().foreground);
        assert_eq!(s.ansi[0], Rgb::hex(0x111111));
        assert_eq!(s.ansi[1], Scheme::pinkstar().ansi[1]);
    }

    #[test]
    fn colour_syntax() {
        assert_eq!(parse_color("#FF3D81"), Some(Rgb::hex(0xff3d81)));
        assert_eq!(parse_color("#fff"), Some(Rgb::new(255, 255, 255)));
        assert_eq!(parse_color("FF3D81"), None);
        assert_eq!(parse_color("#ff3d8"), None);
        assert_eq!(parse_color("#+f3d81"), None);
    }

    #[test]
    fn written_text_reads_back() {
        let mut config = Config::default();
        config.font.family = "DejaVu \"Sans\" Mono".into();
        config.font.size = 12.5;
        config.scrollback.lines = 500;
        config.cursor = CursorConfig {
            shape: Shape::Bar,
            blink: false,
        };
        config.shell.prompt = Some(PromptStyle::Classic);
        config.bell.visual = false;
        config.window.opacity = 0.85;
        config.window.scrollbar = false;
        config.colors.background = Some("#000000".into());
        config.colors.palette = vec!["#111111".into(), "#222222".into()];
        let text = config.to_text();
        let (back, warnings) = Config::parse(&text);
        assert_eq!(warnings, Vec::<String>::new(), "{text}");
        assert_eq!(back, config);
        assert!(text.contains("# "), "comments are kept");
    }

    #[test]
    fn prompt_style_is_unset_until_chosen() {
        assert_eq!(Config::default().shell.prompt, None);
        assert_eq!(Config::default().shell.style(), PromptStyle::PinkStar);
        for style in PromptStyle::ALL {
            let (config, warnings) =
                Config::parse(&format!("[shell]\nprompt = \"{}\"\n", style.id()));
            assert!(warnings.is_empty());
            assert_eq!(config.shell.prompt, Some(style));
        }
        let (old, warnings) = Config::parse("[shell]\nprompt = \"system\"\n");
        assert_eq!(
            (old.shell.prompt, warnings.len()),
            (Some(PromptStyle::Classic), 0)
        );
        let (config, warnings) = Config::parse("[shell]\nprompt = \"bunt\"\n");
        assert_eq!((config.shell.prompt, warnings.len()), (None, 1));
        assert!(!Config::default().to_text().contains("\nprompt ="));
    }

    #[test]
    fn save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pinkstaros").join(FILE_NAME);
        assert_eq!(Config::load(&path), (Config::default(), Vec::new()));
        let mut config = Config::default();
        config.font.size = 15.0;
        save(&path, &config).unwrap();
        assert_eq!(Config::load(&path).0, config);
        std::fs::write(&path, "kaputt").unwrap();
        let (fallback, warnings) = Config::load(&path);
        assert_eq!(fallback, Config::default());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn core_config_follows_the_file() {
        let (config, _) = Config::parse(
            "[cursor]\nshape = \"underline\"\nblink = false\n[scrollback]\nlines = 42\n",
        );
        let core = config.core();
        assert_eq!(core.cursor_shape, CursorShape::Underline);
        assert!(!core.cursor_blink);
        assert_eq!(core.scrollback_lines, 42);
    }
}

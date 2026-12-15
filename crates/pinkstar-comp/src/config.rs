// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `compositor.toml`: loading, migration, defaults and key bindings.
//!
//! A broken file never stops the compositor: every section is read on its
//! own, invalid parts fall back to their defaults and produce a warning.

use std::path::{Path, PathBuf};

use pinkstar_ipc::Action;
use serde::Deserialize;
use smithay::input::keyboard::{xkb, Keysym, ModifiersState};

/// Version written by this compositor.
pub const CURRENT_VERSION: i64 = 1;

/// The commented default file, written on first start.
pub const DEFAULT_FILE: &str = include_str!("../compositor.toml");

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputConfig {
    pub keyboard_layout: String,
    pub keyboard_variant: String,
    pub keyboard_model: String,
    pub keyboard_options: String,
    /// Delay before key repeat starts, in milliseconds.
    pub repeat_delay: i32,
    /// Repeats per second.
    pub repeat_rate: i32,
    pub tap_to_click: bool,
    pub natural_scroll: bool,
    /// Pointer acceleration from -1.0 to 1.0.
    pub pointer_speed: f64,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            keyboard_layout: "de".into(),
            keyboard_variant: String::new(),
            keyboard_model: String::new(),
            keyboard_options: String::new(),
            repeat_delay: 600,
            repeat_rate: 25,
            tap_to_click: true,
            natural_scroll: false,
            pointer_speed: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CursorConfig {
    /// Xcursor theme; empty means `XCURSOR_THEME` or the built-in arrow.
    pub theme: String,
    pub size: u32,
}

impl Default for CursorConfig {
    fn default() -> Self {
        Self {
            theme: String::new(),
            size: 24,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutConfig {
    /// Gap between tiles and to the output edge, in logical pixels.
    pub gaps: i32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            gaps: crate::deco::theme::metrics::GAP,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnimationConfig {
    pub enabled: bool,
}

impl Default for AnimationConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalConfig {
    pub command: Vec<String>,
    /// Opacity of terminal content, 0.4 to 1.0.
    pub opacity: f32,
    /// App ids that count as terminals.
    pub app_ids: Vec<String>,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            command: vec!["foot".into()],
            opacity: 0.9,
            app_ids: vec![
                "foot".into(),
                "footclient".into(),
                "pinkstar-terminal".into(),
            ],
        }
    }
}

/// Lowest and highest terminal opacity and the step of the shortcuts.
pub const OPACITY_RANGE: (f32, f32) = (0.4, 1.0);
pub const OPACITY_STEP: f32 = 0.05;

/// Set `opacity` in the `[terminal]` section of a config text, keeping
/// everything else (comments, order) as it is.
pub fn set_terminal_opacity(text: &str, opacity: f32) -> String {
    let line = format!("opacity = {opacity:.2}");
    let mut out: Vec<String> = Vec::new();
    let mut in_terminal = false;
    let mut done = false;
    for l in text.lines() {
        let trimmed = l.trim();
        if trimmed.starts_with('[') {
            if in_terminal && !done {
                out.push(line.clone());
                done = true;
            }
            in_terminal = trimmed == "[terminal]";
        } else if in_terminal
            && !done
            && trimmed.split('=').next().map(str::trim) == Some("opacity")
        {
            out.push(line.clone());
            done = true;
            continue;
        }
        out.push(l.to_owned());
    }
    if !done {
        if !in_terminal {
            out.push(String::new());
            out.push("[terminal]".into());
        }
        out.push(line);
    }
    let mut result = out.join("\n");
    result.push('\n');
    result
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputConfig {
    /// Connector name such as the one shown by `pinkstarctl state`.
    pub name: String,
    #[serde(default = "default_scale")]
    pub scale: f64,
    /// Position in the global space; outputs without one are placed side by
    /// side from left to right.
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
}

fn default_scale() -> f64 {
    1.0
}

/// Modifier set of a key binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

impl Mods {
    pub fn from_state(state: &ModifiersState) -> Self {
        Self {
            ctrl: state.ctrl,
            alt: state.alt,
            shift: state.shift,
            logo: state.logo,
        }
    }
}

/// What a binding reacts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// A key (unshifted keysym) with modifiers.
    Key(Keysym),
    /// The Super key pressed and released without any other key.
    LogoTap,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub mods: Mods,
    pub trigger: Trigger,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub input: InputConfig,
    pub cursor: CursorConfig,
    pub layout: LayoutConfig,
    pub animations: AnimationConfig,
    pub terminal: TerminalConfig,
    pub outputs: Vec<OutputConfig>,
    pub bindings: Vec<Binding>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            input: InputConfig::default(),
            cursor: CursorConfig::default(),
            layout: LayoutConfig::default(),
            animations: AnimationConfig::default(),
            terminal: TerminalConfig::default(),
            outputs: Vec::new(),
            bindings: default_bindings(),
        }
    }
}

impl Config {
    /// Scale configured for an output.
    pub fn output(&self, name: &str) -> Option<&OutputConfig> {
        self.outputs.iter().find(|o| o.name == name)
    }

    pub fn binding(&self, mods: Mods, trigger: Trigger) -> Option<&Action> {
        self.bindings
            .iter()
            .find(|b| b.mods == mods && b.trigger == trigger)
            .map(|b| &b.action)
    }
}

/// The built-in key bindings as `(combo, action)` text.
pub fn default_binding_text() -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = [
        ("Super+Return", "terminal"),
        ("Super+q", "close"),
        ("Super+Shift+q", "close"),
        ("Super+f", "fullscreen"),
        ("Super+m", "maximize"),
        ("Super+n", "minimize"),
        ("Super+Shift+m", "unminimize"),
        ("Super+t", "toggle-tiling"),
        ("Super+Prior", "opacity up"),
        ("Super+Next", "opacity down"),
        ("Super+KP_Prior", "opacity up"),
        ("Super+KP_Next", "opacity down"),
        ("Super", "emit start-menu-toggle"),
        ("Super+Shift+space", "toggle-floating"),
        ("Print", "screenshot"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_owned(), b.to_owned()))
    .collect();
    for (key, dir) in [
        ("Left", "left"),
        ("Right", "right"),
        ("Up", "up"),
        ("Down", "down"),
    ] {
        list.push((format!("Super+{key}"), format!("focus {dir}")));
        list.push((format!("Super+Shift+{key}"), format!("move {dir}")));
        list.push((format!("Super+Ctrl+{key}"), format!("resize {dir}")));
    }
    for n in 1..=9 {
        list.push((format!("Super+{n}"), format!("desktop {n}")));
        list.push((format!("Super+Shift+{n}"), format!("move-to-desktop {n}")));
    }
    list
}

fn default_bindings() -> Vec<Binding> {
    let mut warnings = Vec::new();
    let mut out = Vec::new();
    for (combo, action) in default_binding_text() {
        if let Some(binding) = parse_binding(&combo, &action, &mut warnings) {
            out.push(binding);
        }
    }
    out
}

/// Parse a combo like `Super+Shift+Return` into modifiers and trigger.
pub fn parse_combo(text: &str) -> Result<(Mods, Trigger), String> {
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let mut mods = Mods::default();
    let Some((key, modifiers)) = parts.split_last() else {
        return Err("empty key combination".into());
    };
    for m in modifiers {
        match m.to_ascii_lowercase().as_str() {
            "super" | "mod" | "logo" | "win" => mods.logo = true,
            "ctrl" | "control" => mods.ctrl = true,
            "alt" => mods.alt = true,
            "shift" => mods.shift = true,
            other => return Err(format!("unknown modifier '{other}'")),
        }
    }
    if key.is_empty() {
        return Err("missing key".into());
    }
    if matches!(
        key.to_ascii_lowercase().as_str(),
        "super" | "mod" | "logo" | "win"
    ) {
        if modifiers.is_empty() {
            return Ok((Mods::default(), Trigger::LogoTap));
        }
        return Err("Super alone cannot be combined with other modifiers".into());
    }
    // Bindings match the unshifted keysym, so letters are stored in lower
    // case and "Super+Shift+q" works as expected.
    let name = match *key {
        "Enter" | "enter" => "Return".to_owned(),
        k if k.chars().count() == 1 => k.to_lowercase(),
        k => k.to_owned(),
    };
    let sym = xkb::keysym_from_name(&name, xkb::KEYSYM_NO_FLAGS);
    let sym = if sym.raw() == 0 {
        xkb::keysym_from_name(&name, xkb::KEYSYM_CASE_INSENSITIVE)
    } else {
        sym
    };
    if sym.raw() == 0 {
        return Err(format!("unknown key '{key}'"));
    }
    Ok((mods, Trigger::Key(sym)))
}

fn parse_binding(combo: &str, action: &str, warnings: &mut Vec<String>) -> Option<Binding> {
    let (mods, trigger) = match parse_combo(combo) {
        Ok(v) => v,
        Err(e) => {
            warnings.push(format!("[keys] '{combo}': {e}"));
            return None;
        }
    };
    match action.parse::<Action>() {
        Ok(action) => Some(Binding {
            mods,
            trigger,
            action,
        }),
        Err(e) => {
            warnings.push(format!("[keys] '{combo}': {e}"));
            None
        }
    }
}

/// Bring an older document to [`CURRENT_VERSION`].
///
/// Version 0 is the draft format without a `version` field: keyboard
/// settings lived in `[keyboard]` (`layout`, `variant`, `options`) and the
/// gap was a top level `gaps` key.
pub fn migrate(mut doc: toml::Table, warnings: &mut Vec<String>) -> toml::Table {
    let version = match doc.get("version") {
        None => 0,
        Some(toml::Value::Integer(v)) => *v,
        Some(other) => {
            warnings.push(format!(
                "'version' must be a number, got {}; treating file as version {CURRENT_VERSION}",
                other.type_str()
            ));
            CURRENT_VERSION
        }
    };
    if version > CURRENT_VERSION {
        warnings.push(format!(
            "file has version {version}, this compositor knows {CURRENT_VERSION}; newer settings are ignored"
        ));
    }
    if version < 1 {
        warnings.push("file has no 'version'; migrated from version 0".into());
        if let Some(toml::Value::Table(keyboard)) = doc.remove("keyboard") {
            let input = doc
                .entry("input")
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let toml::Value::Table(input) = input {
                for (old, new) in [
                    ("layout", "keyboard_layout"),
                    ("variant", "keyboard_variant"),
                    ("model", "keyboard_model"),
                    ("options", "keyboard_options"),
                    ("repeat_delay", "repeat_delay"),
                    ("repeat_rate", "repeat_rate"),
                ] {
                    if let Some(v) = keyboard.get(old) {
                        input.entry(new).or_insert_with(|| v.clone());
                    }
                }
            }
        }
        if let Some(gaps) = doc.remove("gaps") {
            let layout = doc
                .entry("layout")
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let toml::Value::Table(layout) = layout {
                layout.entry("gaps").or_insert(gaps);
            }
        }
    }
    doc.insert(
        "version".into(),
        toml::Value::Integer(CURRENT_VERSION.max(version)),
    );
    doc
}

fn section<T>(doc: &mut toml::Table, name: &str, warnings: &mut Vec<String>) -> T
where
    T: Default + for<'de> Deserialize<'de>,
{
    match doc.remove(name) {
        None => T::default(),
        Some(value) => match value.try_into::<T>() {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!(
                    "[{name}] is invalid, using defaults: {}",
                    e.to_string().trim()
                ));
                T::default()
            }
        },
    }
}

/// Parse the text of `compositor.toml`. Always returns a usable config.
pub fn parse(text: &str) -> (Config, Vec<String>) {
    let mut warnings = Vec::new();
    let doc = match toml::from_str::<toml::Table>(text) {
        Ok(doc) => doc,
        Err(e) => {
            warnings.push(format!(
                "cannot parse file, using defaults: {}",
                e.to_string().trim()
            ));
            return (Config::default(), warnings);
        }
    };
    let mut doc = migrate(doc, &mut warnings);
    doc.remove("version");

    let mut config = Config {
        input: section(&mut doc, "input", &mut warnings),
        cursor: section(&mut doc, "cursor", &mut warnings),
        layout: section(&mut doc, "layout", &mut warnings),
        animations: section(&mut doc, "animations", &mut warnings),
        terminal: section(&mut doc, "terminal", &mut warnings),
        outputs: Vec::new(),
        bindings: default_bindings(),
    };

    if !(0..=64).contains(&config.layout.gaps) {
        warnings.push(format!(
            "[layout] gaps = {} is out of range 0..=64, using {}",
            config.layout.gaps,
            LayoutConfig::default().gaps
        ));
        config.layout.gaps = LayoutConfig::default().gaps;
    }
    if !(8..=256).contains(&config.cursor.size) {
        warnings.push(format!(
            "[cursor] size = {} is out of range 8..=256, using 24",
            config.cursor.size
        ));
        config.cursor.size = 24;
    }
    if config.terminal.command.is_empty() {
        warnings.push("[terminal] command is empty, using foot".into());
        config.terminal.command = TerminalConfig::default().command;
    }
    if !(OPACITY_RANGE.0..=OPACITY_RANGE.1).contains(&config.terminal.opacity) {
        warnings.push(format!(
            "[terminal] opacity = {} is out of range 0.4..=1.0, using 0.9",
            config.terminal.opacity
        ));
        config.terminal.opacity = TerminalConfig::default().opacity;
    }
    if !(1..=10_000).contains(&config.input.repeat_delay)
        || !(0..=1000).contains(&config.input.repeat_rate)
    {
        warnings.push("[input] repeat_delay or repeat_rate out of range, using 600 and 25".into());
        config.input.repeat_delay = 600;
        config.input.repeat_rate = 25;
    }
    config.input.pointer_speed = config.input.pointer_speed.clamp(-1.0, 1.0);

    if let Some(outputs) = doc.remove("output") {
        match outputs {
            toml::Value::Array(items) => {
                for item in items {
                    match item.try_into::<OutputConfig>() {
                        Ok(o) if o.scale.is_finite() && (0.5..=4.0).contains(&o.scale) => {
                            config.outputs.push(o)
                        }
                        Ok(o) => warnings.push(format!(
                            "[[output]] '{}': scale {} out of range 0.5..=4.0, ignored",
                            o.name, o.scale
                        )),
                        Err(e) => warnings.push(format!(
                            "[[output]] entry ignored: {}",
                            e.to_string().trim()
                        )),
                    }
                }
            }
            _ => warnings.push("'output' must be an array of tables ([[output]])".into()),
        }
    }

    if let Some(keys) = doc.remove("keys") {
        match keys {
            toml::Value::Table(keys) => {
                for (combo, value) in keys {
                    let Some(text) = value.as_str() else {
                        warnings.push(format!("[keys] '{combo}': value must be a string"));
                        continue;
                    };
                    let Ok((mods, trigger)) = parse_combo(&combo).map_err(|e| {
                        warnings.push(format!("[keys] '{combo}': {e}"));
                    }) else {
                        continue;
                    };
                    config
                        .bindings
                        .retain(|b| !(b.mods == mods && b.trigger == trigger));
                    if text.trim() == "none" {
                        continue;
                    }
                    if let Some(binding) = parse_binding(&combo, text, &mut warnings) {
                        config.bindings.push(binding);
                    }
                }
            }
            _ => warnings.push("[keys] must be a table".into()),
        }
    }

    // The background moved to `background.toml` of pinkstar-settings; an
    // old section only deserves a word if it held a setting.
    if let Some(toml::Value::Table(old)) = doc.remove("background") {
        if old.values().any(|v| v.as_str() != Some("")) {
            warnings.push(
                "[background] moved to background.toml (see pinkstarctl action background-set), ignored here".into(),
            );
        }
    }
    for unknown in doc.keys() {
        warnings.push(format!("unknown setting '{unknown}' ignored"));
    }
    (config, warnings)
}

/// `$XDG_CONFIG_HOME/pinkstaros` or `~/.config/pinkstaros`.
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })?;
    Some(base.join("pinkstaros"))
}

/// Read and parse a config file. A missing file yields the defaults and, if
/// `create` is set, the commented default file is written for the user.
pub fn load(path: &Path, create: bool) -> (Config, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut warnings = Vec::new();
            if create {
                let written = path
                    .parent()
                    .map(std::fs::create_dir_all)
                    .unwrap_or(Ok(()))
                    .and_then(|()| std::fs::write(path, DEFAULT_FILE));
                if let Err(e) = written {
                    warnings.push(format!("cannot write default {}: {e}", path.display()));
                }
            }
            (Config::default(), warnings)
        }
        Err(e) => (
            Config::default(),
            vec![format!(
                "cannot read {}: {e}, using defaults",
                path.display()
            )],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> Trigger {
        Trigger::Key(xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS))
    }

    const SUPER: Mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
        logo: true,
    };

    #[test]
    fn default_file_matches_defaults() {
        let (config, warnings) = parse(DEFAULT_FILE);
        assert!(warnings.is_empty(), "{warnings:?}");
        let defaults = Config::default();
        assert_eq!(config.input, defaults.input);
        assert_eq!(config.cursor, defaults.cursor);
        assert_eq!(config.layout, defaults.layout);
        assert_eq!(config.animations, defaults.animations);
        assert_eq!(config.terminal, defaults.terminal);
        assert_eq!(config.outputs, defaults.outputs);
        assert_eq!(config.bindings.len(), defaults.bindings.len());
        for binding in &defaults.bindings {
            assert!(config.bindings.contains(binding), "{binding:?} missing");
        }
    }

    #[test]
    fn empty_file_is_version_zero_with_defaults() {
        let (config, warnings) = parse("");
        assert_eq!(config, Config::default());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn broken_file_falls_back_to_defaults() {
        let (config, warnings) = parse("version = 1\n[input\nkeyboard_layout = 'us'");
        assert_eq!(config, Config::default());
        assert!(warnings[0].contains("cannot parse"));
    }

    #[test]
    fn invalid_section_keeps_others() {
        let text = r#"
            version = 1
            [input]
            keyboard_layout = 3
            [layout]
            gaps = 8
            [cursor]
            colour = "pink"
        "#;
        let (config, warnings) = parse(text);
        assert_eq!(config.input, InputConfig::default());
        assert_eq!(config.layout.gaps, 8);
        assert_eq!(config.cursor, CursorConfig::default());
        assert_eq!(warnings.len(), 2, "{warnings:?}");
    }

    #[test]
    fn range_checks() {
        let (config, warnings) = parse(
            "version = 1\n[layout]\ngaps = 500\n[cursor]\nsize = 2\n[terminal]\ncommand = []\n",
        );
        assert_eq!(config.layout.gaps, LayoutConfig::default().gaps);
        assert_eq!(config.cursor.size, 24);
        assert_eq!(config.terminal.command, vec!["foot".to_owned()]);
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn migrates_version_zero() {
        let text = r#"
            gaps = 12
            [keyboard]
            layout = "us"
            options = "caps:escape"
        "#;
        let (config, warnings) = parse(text);
        assert_eq!(config.input.keyboard_layout, "us");
        assert_eq!(config.input.keyboard_options, "caps:escape");
        assert_eq!(config.layout.gaps, 12);
        assert!(warnings.iter().any(|w| w.contains("version 0")));
        assert!(
            !warnings.iter().any(|w| w.contains("unknown")),
            "{warnings:?}"
        );
    }

    #[test]
    fn migration_keeps_new_values() {
        let mut warnings = Vec::new();
        let doc: toml::Table =
            toml::from_str("[keyboard]\nlayout = 'us'\n[input]\nkeyboard_layout = 'fr'\n")
                .unwrap_or_default();
        let doc = migrate(doc, &mut warnings);
        let layout = doc
            .get("input")
            .and_then(|i| i.get("keyboard_layout"))
            .and_then(|v| v.as_str());
        assert_eq!(layout, Some("fr"));
        assert_eq!(doc.get("version").and_then(|v| v.as_integer()), Some(1));
    }

    #[test]
    fn future_version_warns_but_loads() {
        let (config, warnings) = parse("version = 7\n[layout]\ngaps = 0\n");
        assert_eq!(config.layout.gaps, 0);
        assert!(warnings[0].contains("version 7"));
    }

    #[test]
    fn combos() {
        assert_eq!(parse_combo("Super+Return"), Ok((SUPER, key("Return"))));
        assert_eq!(parse_combo("Mod+Enter"), Ok((SUPER, key("Return"))));
        assert_eq!(
            parse_combo("Super+Shift+Q").map(|(m, t)| (m.shift, t)),
            Ok((true, key("q")))
        );
        assert_eq!(parse_combo("print").map(|(_, t)| t), Ok(key("Print")));
        assert_eq!(
            parse_combo("Super"),
            Ok((Mods::default(), Trigger::LogoTap))
        );
        assert!(parse_combo("Super+Hyper+x").is_err());
        assert!(parse_combo("Super+").is_err());
        assert!(parse_combo("Super+NoSuchKey").is_err());
        assert!(parse_combo("Ctrl+Super").is_err());
    }

    #[test]
    fn default_bindings_cover_required_shortcuts() {
        let config = Config::default();
        assert_eq!(
            config.binding(SUPER, key("Return")),
            Some(&Action::Terminal)
        );
        assert_eq!(config.binding(SUPER, key("q")), Some(&Action::Close));
        assert_eq!(config.binding(SUPER, key("5")), Some(&Action::Desktop(5)));
        let shift = Mods {
            shift: true,
            ..SUPER
        };
        assert_eq!(
            config.binding(shift, key("9")),
            Some(&Action::MoveToDesktop(9))
        );
        assert_eq!(
            config.binding(shift, key("space")),
            Some(&Action::ToggleFloating)
        );
        assert_eq!(
            config.binding(SUPER, key("Left")),
            Some(&Action::Focus(pinkstar_ipc::Direction::Left))
        );
        assert_eq!(
            config.binding(Mods::default(), key("Print")),
            Some(&Action::Screenshot)
        );
        assert_eq!(config.bindings.len(), default_binding_text().len());
    }

    #[test]
    fn new_defaults_reach_existing_configs() {
        // An older file without the newer bindings still gets them.
        let (config, _) = parse("version = 1\n[keys]\n\"Super+Return\" = \"terminal\"\n");
        assert_eq!(
            config.binding(SUPER, key("Prior")),
            Some(&Action::Opacity(true))
        );
        assert_eq!(config.binding(SUPER, key("t")), Some(&Action::ToggleTiling));
    }

    #[test]
    fn user_keys_override_add_and_remove() {
        let text = r#"
            version = 1
            [keys]
            "Super+Return" = "spawn alacritty"
            "Super+e" = "emit launcher"
            "Super+q" = "none"
            "Super+x" = "explode"
            "Hyper+y" = "close"
        "#;
        let (config, warnings) = parse(text);
        assert_eq!(
            config.binding(SUPER, key("Return")),
            Some(&Action::Spawn(vec!["alacritty".into()]))
        );
        assert_eq!(
            config.binding(SUPER, key("e")),
            Some(&Action::Emit("launcher".into()))
        );
        assert_eq!(config.binding(SUPER, key("q")), None);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
    }

    #[test]
    fn opacity_is_written_into_terminal_section() {
        let text = "version = 1\n# Kommentar\n[terminal]\ncommand = [\"foot\"]\nopacity = 0.90\n\n[keys]\n";
        let changed = set_terminal_opacity(text, 0.85);
        assert!(changed.contains("opacity = 0.85"));
        assert!(changed.contains("# Kommentar"));
        assert_eq!(parse(&changed).0.terminal.opacity, 0.85);
        let added = set_terminal_opacity(
            "version = 1\n[terminal]\ncommand = [\"foot\"]\n[keys]\n",
            0.5,
        );
        assert_eq!(parse(&added).0.terminal.opacity, 0.5);
        let appended = set_terminal_opacity("version = 1\n", 0.7);
        assert_eq!(parse(&appended).0.terminal.opacity, 0.7);
        let (_, warnings) = parse("version = 1\n[terminal]\nopacity = 0.1\n");
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn outputs() {
        let text = r#"
            version = 1
            [[output]]
            name = "A-1"
            scale = 1.5
            [[output]]
            name = "B-1"
            scale = 9.0
            [[output]]
            scale = 1.0
        "#;
        let (config, warnings) = parse(text);
        assert_eq!(config.outputs.len(), 1);
        assert_eq!(config.output("A-1").map(|o| o.scale), Some(1.5));
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn old_background_section_is_dropped() {
        let (_, warnings) = parse("version = 1\n[background]\nimage = \"\"\ndirectory = \"\"\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        let (_, warnings) = parse("version = 1\n[background]\nimage = \"/a.jpg\"\n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn unknown_top_level_keys_warn() {
        let (_, warnings) = parse("version = 1\nwallpaper = 'x'\n");
        assert_eq!(
            warnings,
            vec!["unknown setting 'wallpaper' ignored".to_owned()]
        );
    }

    #[test]
    fn load_writes_default_file() {
        let dir = std::env::temp_dir().join(format!("pinkstar-config-test-{}", std::process::id()));
        let path = dir.join("compositor.toml");
        let (config, warnings) = load(&path, true);
        assert_eq!(config, Config::default());
        assert!(warnings.is_empty());
        assert_eq!(
            std::fs::read_to_string(&path).ok().as_deref(),
            Some(DEFAULT_FILE)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

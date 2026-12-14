// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Colours and metrics of the design language (see docs/DESIGN.md).
//!
//! [`Theme`] is the single source every widget reads its colours, plastic
//! gradients, metrics, fonts and animation timing from. The constant modules
//! below are the brand values the default theme is built from; the compositor
//! uses them directly for its decorations.

use crate::text::FontSpec;

/// An sRGB colour with straight (not premultiplied) alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn to_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.r, self.g, self.b, self.a)
    }

    /// Linear interpolation in sRGB space, `t` in `0.0..=1.0`.
    pub fn mix(self, other: Rgba, t: f32) -> Rgba {
        let t = t.clamp(0.0, 1.0);
        let lerp = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Rgba {
            r: lerp(self.r, other.r),
            g: lerp(self.g, other.g),
            b: lerp(self.b, other.b),
            a: lerp(self.a, other.a),
        }
    }

    /// Colour as `[r, g, b, a]` floats with premultiplied alpha, as used by
    /// GPU clear colours.
    pub fn to_premultiplied_f32(self) -> [f32; 4] {
        let a = f32::from(self.a) / 255.0;
        [
            f32::from(self.r) / 255.0 * a,
            f32::from(self.g) / 255.0 * a,
            f32::from(self.b) / 255.0 * a,
            a,
        ]
    }
}

/// Brand colours from `farben.css` of PinkStarOS.
pub mod colors {
    use super::Rgba;

    pub const PINK: Rgba = Rgba::rgb(0xFF, 0x3D, 0x81);
    pub const PINK_LIGHT: Rgba = Rgba::rgb(0xFF, 0xC4, 0xD3);
    pub const PINK_DARK: Rgba = Rgba::rgb(0xC1, 0x3A, 0x5C);
    pub const WINE: Rgba = Rgba::rgb(0x7A, 0x15, 0x35);
    pub const NIGHT: Rgba = Rgba::rgb(0x3A, 0x08, 0x18);
    pub const INK: Rgba = Rgba::rgb(0x0B, 0x0B, 0x0F);
    pub const GRAY: Rgba = Rgba::rgb(0x6E, 0x6E, 0x7E);
    pub const LIGHT_GRAY: Rgba = Rgba::rgb(0xC4, 0xC4, 0xD2);
    pub const WHITE: Rgba = Rgba::rgb(0xFF, 0xFF, 0xFF);

    /// Graphite ramp of the active title bar and frame.
    pub const GRAPHITE_LIGHT: Rgba = Rgba::rgb(0x4A, 0x4A, 0x56);
    pub const GRAPHITE_TOP: Rgba = Rgba::rgb(0x3A, 0x3A, 0x44);
    pub const GRAPHITE_MID: Rgba = Rgba::rgb(0x1C, 0x1C, 0x22);
    pub const GRAPHITE_FACE: Rgba = Rgba::rgb(0x2A, 0x2A, 0x32);

    /// Flat mid grey ramp of inactive title bars and frames.
    pub const INACTIVE_LIGHT: Rgba = Rgba::rgb(0x9A, 0x9A, 0xA8);
    pub const INACTIVE_TOP: Rgba = Rgba::rgb(0x80, 0x80, 0x8E);
    pub const INACTIVE_MID: Rgba = Rgba::rgb(0x6E, 0x6E, 0x7E);
    pub const INACTIVE_BOTTOM: Rgba = Rgba::rgb(0x5C, 0x5C, 0x6A);
    pub const INACTIVE_SHADOW: Rgba = Rgba::rgb(0x50, 0x50, 0x5C);
    pub const INACTIVE_TEXT: Rgba = LIGHT_GRAY;

    /// Glass button ramp (white to grey).
    pub const GLASS_TOP: Rgba = Rgba::rgb(0xF4, 0xF4, 0xF8);
    pub const GLASS_BOTTOM: Rgba = Rgba::rgb(0x8A, 0x8A, 0x98);
}

/// Sizes in logical pixels. Everything sits on a 4 px grid.
pub mod metrics {
    pub const GRID: i32 = 4;
    pub const TITLEBAR_HEIGHT: i32 = 28;
    pub const BORDER: i32 = 4;
    pub const CORNER_RADIUS: f32 = 6.0;
    pub const BUTTON_SIZE: i32 = 20;
    pub const BUTTON_SPACING: i32 = 4;
    pub const BUTTON_MARGIN: i32 = 4;
    pub const BUTTON_RADIUS: f32 = 4.0;
    pub const TITLE_INSET: i32 = 8;
    /// Pink accent line at the bottom of the active title bar.
    pub const ACCENT_LINE: i32 = 2;
    pub const PANEL_HEIGHT: i32 = 36;
    pub const GAP: i32 = 4;
    /// 10 pt at 96 dpi.
    pub const UI_FONT_PX: f32 = 13.0;
    pub const ANIMATION_FAST_MS: u32 = 120;
    pub const ANIMATION_SLOW_MS: u32 = 200;
}

/// Cubic ease-out used by all animations, `t` in `0.0..=1.0`.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Parse `#RRGGBB` or `#RRGGBBAA`.
pub fn parse_color(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#')?;
    if !hex.is_ascii() || !(hex.len() == 6 || hex.len() == 8) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    let a = if hex.len() == 8 { byte(6)? } else { 255 };
    Some(Rgba {
        r: byte(0)?,
        g: byte(2)?,
        b: byte(4)?,
        a,
    })
}

/// Named colours of a theme. Widgets only ever use these slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub pink: Rgba,
    pub pink_light: Rgba,
    pub pink_dark: Rgba,
    pub wine: Rgba,
    pub night: Rgba,
    pub ink: Rgba,
    pub gray: Rgba,
    pub light_gray: Rgba,
    pub white: Rgba,
    /// Window background.
    pub window: Rgba,
    /// Top and bottom of chrome bars (menu bar, tab strip, toolbars).
    pub chrome_top: Rgba,
    pub chrome_bottom: Rgba,
    /// Background of fields, lists and other content areas.
    pub surface: Rgba,
    /// Every second row of a list.
    pub surface_alt: Rgba,
    /// Outline of controls.
    pub border: Rgba,
    /// Light and dark halves of etched lines (separators, group boxes).
    pub etch_light: Rgba,
    pub etch_dark: Rgba,
    pub text: Rgba,
    pub text_dim: Rgba,
    pub text_disabled: Rgba,
    pub text_on_accent: Rgba,
    pub selection: Rgba,
    pub selection_text: Rgba,
    /// Selection in a widget that does not have the keyboard focus.
    pub selection_inactive: Rgba,
    pub focus: Rgba,
    /// Row or item under the pointer.
    pub hover: Rgba,
    pub tooltip: Rgba,
    pub shadow: Rgba,
}

impl Default for Palette {
    fn default() -> Self {
        use colors::*;
        Self {
            pink: PINK,
            pink_light: PINK_LIGHT,
            pink_dark: PINK_DARK,
            wine: WINE,
            night: NIGHT,
            ink: INK,
            gray: GRAY,
            light_gray: LIGHT_GRAY,
            white: WHITE,
            window: Rgba::rgb(0xF5, 0xEE, 0xF1),
            chrome_top: Rgba::rgb(0xFD, 0xF8, 0xFA),
            chrome_bottom: Rgba::rgb(0xEA, 0xDC, 0xE2),
            surface: WHITE,
            surface_alt: Rgba::rgb(0xFD, 0xF3, 0xF6),
            border: Rgba::rgb(0x9C, 0x82, 0x8D),
            etch_light: WHITE,
            etch_dark: Rgba::rgb(0xD3, 0xBF, 0xC7),
            text: INK,
            text_dim: GRAY,
            text_disabled: Rgba::rgb(0xA8, 0x9C, 0xA2),
            text_on_accent: WHITE,
            selection: PINK,
            selection_text: WHITE,
            selection_inactive: Rgba::rgb(0xEC, 0xD5, 0xDE),
            focus: PINK,
            hover: Rgba::rgb(0xFF, 0xE4, 0xEC),
            tooltip: Rgba::rgb(0xFF, 0xF3, 0xF6),
            shadow: NIGHT,
        }
    }
}

/// Sizes in logical pixels, all on the 4 px grid except hairlines.
#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub grid: f32,
    pub radius: f32,
    pub radius_large: f32,
    /// Height of buttons, fields, combo boxes.
    pub control_height: f32,
    /// Inner horizontal padding of buttons and fields.
    pub control_padding: f32,
    /// Padding of windows, dialogs and group boxes.
    pub padding: f32,
    pub spacing: f32,
    pub spacing_small: f32,
    pub row_height: f32,
    pub indent: f32,
    pub scrollbar: f32,
    pub focus_width: f32,
    pub focus_gap: f32,
    pub check_size: f32,
    pub switch_width: f32,
    pub switch_height: f32,
    pub slider_thumb: f32,
    pub slider_track: f32,
    pub progress_height: f32,
    pub menu_bar_height: f32,
    pub menu_item_height: f32,
    pub menu_min_width: f32,
    pub tab_height: f32,
    pub splitter: f32,
    pub icon_small: f32,
    pub icon_large: f32,
    pub grid_cell_width: f32,
    pub grid_cell_height: f32,
    /// Pixels scrolled per wheel step.
    pub wheel_step: f32,
    pub shadow: f32,
    pub spinner: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            grid: metrics::GRID as f32,
            radius: 4.0,
            radius_large: metrics::CORNER_RADIUS,
            control_height: 24.0,
            control_padding: 12.0,
            padding: 12.0,
            spacing: 8.0,
            spacing_small: 4.0,
            row_height: 24.0,
            indent: 16.0,
            scrollbar: 16.0,
            focus_width: 2.0,
            focus_gap: 1.0,
            check_size: 16.0,
            switch_width: 36.0,
            switch_height: 20.0,
            slider_thumb: 16.0,
            slider_track: 4.0,
            progress_height: 16.0,
            menu_bar_height: 24.0,
            menu_item_height: 24.0,
            menu_min_width: 160.0,
            tab_height: 28.0,
            splitter: 8.0,
            icon_small: 16.0,
            icon_large: 48.0,
            grid_cell_width: 96.0,
            grid_cell_height: 88.0,
            wheel_step: 48.0,
            shadow: 4.0,
            spinner: 32.0,
        }
    }
}

impl Metrics {
    /// Space a focus ring needs outside of a widget.
    pub fn focus_outset(&self) -> f32 {
        self.focus_width + self.focus_gap
    }
}

/// Fonts used by the widgets.
#[derive(Debug, Clone, PartialEq)]
pub struct Fonts {
    pub ui: FontSpec,
    pub ui_bold: FontSpec,
    pub small: FontSpec,
    pub heading: FontSpec,
    pub mono: FontSpec,
}

impl Default for Fonts {
    fn default() -> Self {
        let size = metrics::UI_FONT_PX;
        Self {
            ui: FontSpec::ui(size),
            ui_bold: FontSpec::ui_semibold(size),
            small: FontSpec::ui(11.0),
            heading: FontSpec {
                mono: false,
                weight: 700,
                size: 17.0,
            },
            mono: FontSpec {
                mono: true,
                weight: 400,
                size,
            },
        }
    }
}

/// Animation timing; `enabled = false` makes every transition instant.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub enabled: bool,
    pub fast_ms: u32,
    pub slow_ms: u32,
}

impl Default for Animation {
    fn default() -> Self {
        Self {
            enabled: true,
            fast_ms: metrics::ANIMATION_FAST_MS,
            slow_ms: metrics::ANIMATION_SLOW_MS,
        }
    }
}

/// Which plastic recipe a surface uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlasticKind {
    /// Ordinary push buttons, combo boxes, scrollbar arrows.
    Button,
    /// Default buttons, checked toggles, check marks, slider fill.
    Accent,
    /// Scrollbar and slider thumbs.
    Thumb,
}

/// Interaction state that changes how a surface is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VisualState {
    /// Hover highlight from 0.0 to 1.0; animated by the widgets.
    pub hover: f32,
    pub pressed: bool,
    pub disabled: bool,
}

/// Colours of one plastic surface: outline, three-stop body gradient, gloss
/// on the upper half and the text drawn on top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plastic {
    pub outline: Rgba,
    pub top: Rgba,
    pub mid: Rgba,
    pub bottom: Rgba,
    pub gloss_top: u8,
    pub gloss_bottom: u8,
    pub text: Rgba,
    pub text_shadow: Option<Rgba>,
}

/// The complete look of the kit.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Theme {
    pub palette: Palette,
    pub metrics: Metrics,
    pub fonts: Fonts,
    pub animation: Animation,
}

/// Why a theme file was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeError {
    Syntax(String),
    UnknownSection(String),
    UnknownKey(String),
    BadValue(String),
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ThemeError::Syntax(e) => write!(f, "Syntaxfehler: {e}"),
            ThemeError::UnknownSection(s) => write!(f, "unbekannter Abschnitt [{s}]"),
            ThemeError::UnknownKey(k) => write!(f, "unbekannter Schlüssel {k}"),
            ThemeError::BadValue(k) => write!(f, "ungültiger Wert für {k}"),
        }
    }
}

impl std::error::Error for ThemeError {}

impl Theme {
    /// The default theme with overrides from a TOML document:
    ///
    /// ```toml
    /// [palette]
    /// pink = "#FF3D81"
    /// [metrics]
    /// radius = 4
    /// [fonts]
    /// size = 13
    /// [animation]
    /// enabled = false
    /// ```
    pub fn parse(source: &str) -> Result<Theme, ThemeError> {
        let table: toml::Table = source
            .parse()
            .map_err(|e: toml::de::Error| ThemeError::Syntax(e.message().to_owned()))?;
        let mut theme = Theme::default();
        for (section, value) in &table {
            let entries = value
                .as_table()
                .ok_or_else(|| ThemeError::UnknownSection(section.clone()))?;
            for (key, value) in entries {
                let name = format!("{section}.{key}");
                let bad = || ThemeError::BadValue(name.clone());
                match section.as_str() {
                    "palette" => {
                        let slot = theme
                            .palette
                            .slot(key)
                            .ok_or_else(|| ThemeError::UnknownKey(name.clone()))?;
                        *slot = value.as_str().and_then(parse_color).ok_or_else(bad)?;
                    }
                    "metrics" => {
                        let slot = theme
                            .metrics
                            .slot(key)
                            .ok_or_else(|| ThemeError::UnknownKey(name.clone()))?;
                        let v = number(value).ok_or_else(bad)?;
                        if !(0.0..=512.0).contains(&v) {
                            return Err(bad());
                        }
                        *slot = v;
                    }
                    "fonts" => {
                        let v = number(value).filter(|v| (6.0..=72.0).contains(v));
                        let v = v.ok_or_else(bad)?;
                        match key.as_str() {
                            "size" => {
                                let f = &mut theme.fonts;
                                f.ui.size = v;
                                f.ui_bold.size = v;
                                f.mono.size = v;
                            }
                            "small" => theme.fonts.small.size = v,
                            "heading" => theme.fonts.heading.size = v,
                            _ => return Err(ThemeError::UnknownKey(name)),
                        }
                    }
                    "animation" => match key.as_str() {
                        "enabled" => theme.animation.enabled = value.as_bool().ok_or_else(bad)?,
                        "fast_ms" | "slow_ms" => {
                            let v = value
                                .as_integer()
                                .and_then(|v| u32::try_from(v).ok())
                                .filter(|v| *v <= 2000)
                                .ok_or_else(bad)?;
                            if key == "fast_ms" {
                                theme.animation.fast_ms = v;
                            } else {
                                theme.animation.slow_ms = v;
                            }
                        }
                        _ => return Err(ThemeError::UnknownKey(name)),
                    },
                    _ => return Err(ThemeError::UnknownSection(section.clone())),
                }
            }
        }
        Ok(theme)
    }

    /// Colours of a plastic surface in the given state.
    pub fn plastic(&self, kind: PlasticKind, state: VisualState) -> Plastic {
        let p = &self.palette;
        let mut s = match kind {
            PlasticKind::Button => Plastic {
                outline: p.border,
                top: p.white,
                mid: Rgba::rgb(0xF6, 0xEC, 0xF0),
                bottom: Rgba::rgb(0xE4, 0xD0, 0xD8),
                gloss_top: 160,
                gloss_bottom: 20,
                text: p.text,
                text_shadow: Some(p.white.with_alpha(160)),
            },
            PlasticKind::Accent => Plastic {
                outline: p.wine,
                top: p.pink_light.mix(p.pink, 0.35),
                mid: p.pink,
                bottom: p.pink_dark,
                gloss_top: 150,
                gloss_bottom: 25,
                text: p.text_on_accent,
                text_shadow: Some(p.wine.with_alpha(170)),
            },
            PlasticKind::Thumb => Plastic {
                outline: p.pink_dark.mix(p.wine, 0.5),
                top: p.pink_light.mix(p.white, 0.4),
                mid: p.pink_light,
                bottom: p.pink_light.mix(p.pink, 0.45),
                gloss_top: 170,
                gloss_bottom: 30,
                text: p.text,
                text_shadow: None,
            },
        };
        let h = state.hover.clamp(0.0, 1.0);
        if h > 0.0 {
            match kind {
                PlasticKind::Button => {
                    s.outline = s.outline.mix(p.pink_dark, h * 0.8);
                    s.mid = s.mid.mix(p.hover, h);
                    s.bottom = s.bottom.mix(p.pink_light, h * 0.8);
                }
                PlasticKind::Accent | PlasticKind::Thumb => {
                    s.top = s.top.mix(p.white, h * 0.3);
                    s.mid = s.mid.mix(p.white, h * 0.15);
                    s.bottom = s.bottom.mix(p.white, h * 0.1);
                }
            }
        }
        if state.pressed {
            // Lit from below: the plastic looks pushed into the surface.
            s.outline = s.outline.mix(p.wine, 0.4);
            let darker = |c: Rgba| c.mix(p.pink_dark, 0.18);
            let (top, bottom) = (s.top, s.bottom);
            s.top = darker(bottom);
            s.mid = darker(s.mid);
            s.bottom = darker(top);
            s.gloss_top /= 3;
            s.gloss_bottom = 0;
        }
        if state.disabled {
            let flat = |c: Rgba| c.mix(p.window, 0.6);
            s.outline = p.border.mix(p.window, 0.5);
            s.top = flat(s.top);
            s.mid = flat(s.mid);
            s.bottom = flat(s.bottom);
            s.gloss_top /= 2;
            s.text = p.text_disabled;
            s.text_shadow = Some(p.white.with_alpha(200));
        }
        s
    }

    /// Duration of a short transition, zero when animations are off.
    pub fn fast(&self) -> std::time::Duration {
        self.duration(self.animation.fast_ms)
    }

    /// Duration of a longer transition, zero when animations are off.
    pub fn slow(&self) -> std::time::Duration {
        self.duration(self.animation.slow_ms)
    }

    fn duration(&self, ms: u32) -> std::time::Duration {
        if self.animation.enabled {
            std::time::Duration::from_millis(u64::from(ms))
        } else {
            std::time::Duration::ZERO
        }
    }
}

fn number(value: &toml::Value) -> Option<f32> {
    match value {
        toml::Value::Integer(i) => Some(*i as f32),
        toml::Value::Float(f) => Some(*f as f32),
        _ => None,
    }
}

impl Palette {
    fn slot(&mut self, name: &str) -> Option<&mut Rgba> {
        Some(match name {
            "pink" => &mut self.pink,
            "pink_light" => &mut self.pink_light,
            "pink_dark" => &mut self.pink_dark,
            "wine" => &mut self.wine,
            "night" => &mut self.night,
            "ink" => &mut self.ink,
            "gray" => &mut self.gray,
            "light_gray" => &mut self.light_gray,
            "white" => &mut self.white,
            "window" => &mut self.window,
            "chrome_top" => &mut self.chrome_top,
            "chrome_bottom" => &mut self.chrome_bottom,
            "surface" => &mut self.surface,
            "surface_alt" => &mut self.surface_alt,
            "border" => &mut self.border,
            "etch_light" => &mut self.etch_light,
            "etch_dark" => &mut self.etch_dark,
            "text" => &mut self.text,
            "text_dim" => &mut self.text_dim,
            "text_disabled" => &mut self.text_disabled,
            "text_on_accent" => &mut self.text_on_accent,
            "selection" => &mut self.selection,
            "selection_text" => &mut self.selection_text,
            "selection_inactive" => &mut self.selection_inactive,
            "focus" => &mut self.focus,
            "hover" => &mut self.hover,
            "tooltip" => &mut self.tooltip,
            "shadow" => &mut self.shadow,
            _ => return None,
        })
    }
}

impl Metrics {
    fn slot(&mut self, name: &str) -> Option<&mut f32> {
        Some(match name {
            "radius" => &mut self.radius,
            "radius_large" => &mut self.radius_large,
            "control_height" => &mut self.control_height,
            "control_padding" => &mut self.control_padding,
            "padding" => &mut self.padding,
            "spacing" => &mut self.spacing,
            "spacing_small" => &mut self.spacing_small,
            "row_height" => &mut self.row_height,
            "indent" => &mut self.indent,
            "scrollbar" => &mut self.scrollbar,
            "focus_width" => &mut self.focus_width,
            "focus_gap" => &mut self.focus_gap,
            "check_size" => &mut self.check_size,
            "switch_width" => &mut self.switch_width,
            "switch_height" => &mut self.switch_height,
            "slider_thumb" => &mut self.slider_thumb,
            "slider_track" => &mut self.slider_track,
            "progress_height" => &mut self.progress_height,
            "menu_bar_height" => &mut self.menu_bar_height,
            "menu_item_height" => &mut self.menu_item_height,
            "menu_min_width" => &mut self.menu_min_width,
            "tab_height" => &mut self.tab_height,
            "splitter" => &mut self.splitter,
            "icon_small" => &mut self.icon_small,
            "icon_large" => &mut self.icon_large,
            "grid_cell_width" => &mut self.grid_cell_width,
            "grid_cell_height" => &mut self.grid_cell_height,
            "wheel_step" => &mut self.wheel_step,
            "shadow" => &mut self.shadow,
            "spinner" => &mut self.spinner,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_endpoints() {
        assert_eq!(colors::PINK.mix(colors::WINE, 0.0), colors::PINK);
        assert_eq!(colors::PINK.mix(colors::WINE, 1.0), colors::WINE);
        assert_eq!(colors::PINK.mix(colors::WINE, 7.0), colors::WINE);
    }

    #[test]
    fn ease_out_is_monotonic_and_bounded() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        let mut last = 0.0;
        for i in 1..=10 {
            let v = ease_out(i as f32 / 10.0);
            assert!(v > last);
            last = v;
        }
    }

    #[test]
    fn metrics_follow_grid() {
        for value in [
            metrics::TITLEBAR_HEIGHT,
            metrics::BORDER,
            metrics::BUTTON_SIZE,
            metrics::BUTTON_SPACING,
            metrics::PANEL_HEIGHT,
            metrics::GAP,
            metrics::TITLE_INSET,
        ] {
            assert_eq!(value % metrics::GRID, 0, "{value} is off grid");
        }
    }

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("#FF3D81"), Some(colors::PINK));
        assert_eq!(
            parse_color("#ff3d8180"),
            Some(colors::PINK.with_alpha(0x80))
        );
        assert_eq!(parse_color("FF3D81"), None);
        assert_eq!(parse_color("#FF3D8"), None);
        assert_eq!(parse_color("#GG3D81"), None);
        assert_eq!(parse_color("#ÄÄ3D81"), None);
    }

    #[test]
    fn default_theme_uses_brand_colors_and_grid() {
        let t = Theme::default();
        assert_eq!(t.palette.pink, colors::PINK);
        assert_eq!(t.palette.text, colors::INK);
        let m = &t.metrics;
        for v in [
            m.radius,
            m.control_height,
            m.control_padding,
            m.padding,
            m.spacing,
            m.spacing_small,
            m.row_height,
            m.scrollbar,
            m.check_size,
            m.switch_width,
            m.switch_height,
            m.menu_item_height,
            m.tab_height,
            m.splitter,
        ] {
            assert_eq!(v % m.grid, 0.0, "{v} is off grid");
        }
    }

    #[test]
    fn theme_overrides_are_applied() {
        let t = Theme::parse(
            "[palette]\npink = \"#112233\"\n[metrics]\nradius = 2\nrow_height = 28.0\n\
             [fonts]\nsize = 14\n[animation]\nenabled = false\nfast_ms = 100\n",
        );
        let Ok(t) = t else {
            panic!("{t:?}");
        };
        assert_eq!(t.palette.pink, Rgba::rgb(0x11, 0x22, 0x33));
        assert_eq!(t.metrics.radius, 2.0);
        assert_eq!(t.metrics.row_height, 28.0);
        assert_eq!(t.fonts.ui.size, 14.0);
        assert_eq!(t.fonts.mono.size, 14.0);
        assert!(!t.animation.enabled);
        assert_eq!(t.animation.fast_ms, 100);
        assert_eq!(t.fast(), std::time::Duration::ZERO);
        assert_eq!(Theme::parse(""), Ok(Theme::default()));
    }

    #[test]
    fn theme_errors_are_specific() {
        assert!(matches!(
            Theme::parse("[palette"),
            Err(ThemeError::Syntax(_))
        ));
        assert_eq!(
            Theme::parse("[colours]\npink = \"#000000\""),
            Err(ThemeError::UnknownSection("colours".into()))
        );
        assert_eq!(
            Theme::parse("[palette]\npurple = \"#000000\""),
            Err(ThemeError::UnknownKey("palette.purple".into()))
        );
        assert_eq!(
            Theme::parse("[palette]\npink = 3"),
            Err(ThemeError::BadValue("palette.pink".into()))
        );
        assert_eq!(
            Theme::parse("[metrics]\nradius = -1"),
            Err(ThemeError::BadValue("metrics.radius".into()))
        );
        assert_eq!(
            Theme::parse("[fonts]\nsize = 200"),
            Err(ThemeError::BadValue("fonts.size".into()))
        );
        assert_eq!(
            Theme::parse("version = 1"),
            Err(ThemeError::UnknownSection("version".into()))
        );
    }

    #[test]
    fn plastic_states_differ() {
        let t = Theme::default();
        let normal = t.plastic(PlasticKind::Button, VisualState::default());
        let hover = t.plastic(
            PlasticKind::Button,
            VisualState {
                hover: 1.0,
                ..VisualState::default()
            },
        );
        let pressed = t.plastic(
            PlasticKind::Button,
            VisualState {
                pressed: true,
                ..VisualState::default()
            },
        );
        let disabled = t.plastic(
            PlasticKind::Button,
            VisualState {
                disabled: true,
                ..VisualState::default()
            },
        );
        assert_ne!(normal, hover);
        assert_ne!(normal, pressed);
        assert_eq!(disabled.text, t.palette.text_disabled);
        assert!(pressed.top.r <= normal.bottom.r);
    }

    #[test]
    fn premultiplied_clear_color() {
        let c = colors::WHITE.with_alpha(0).to_premultiplied_f32();
        assert_eq!(c, [0.0, 0.0, 0.0, 0.0]);
    }
}

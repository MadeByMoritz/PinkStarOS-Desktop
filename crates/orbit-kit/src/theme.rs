// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The single theme source of the kit.
//!
//! [`Theme`] holds every colour, plastic recipe, metric, font and animation
//! timing a widget may use; widgets never contain colour or size literals.
//! The default is the dark PinkStarOS look that matches the window frames of
//! the compositor: black and graphite surfaces, white text and pink as a
//! small accent.

use crate::text::FontSpec;
use orbit_i18n::tr;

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

    /// Same colour with its alpha multiplied by `f`.
    pub fn fade(self, f: f32) -> Rgba {
        self.with_alpha((f32::from(self.a) * f.clamp(0.0, 1.0)).round() as u8)
    }
}

/// Brand colours from `farben.css` of PinkStarOS and the graphite ramp of
/// the window frames.
pub mod colors {
    use super::Rgba;

    pub const PINK: Rgba = Rgba::rgb(0xFF, 0x3D, 0x81);
    pub const PINK_LIGHT: Rgba = Rgba::rgb(0xFF, 0xC4, 0xD3);
    pub const PINK_DARK: Rgba = Rgba::rgb(0xC1, 0x3A, 0x5C);
    pub const WINE: Rgba = Rgba::rgb(0x7A, 0x15, 0x35);
    pub const INK: Rgba = Rgba::rgb(0x0B, 0x0B, 0x0F);
    pub const GRAY: Rgba = Rgba::rgb(0x6E, 0x6E, 0x7E);
    pub const LIGHT_GRAY: Rgba = Rgba::rgb(0xC4, 0xC4, 0xD2);
    pub const WHITE: Rgba = Rgba::rgb(0xFF, 0xFF, 0xFF);

    /// Graphite ramp of the active title bar and frame.
    pub const GRAPHITE_LIGHT: Rgba = Rgba::rgb(0x4A, 0x4A, 0x56);
    pub const GRAPHITE_TOP: Rgba = Rgba::rgb(0x3A, 0x3A, 0x44);
    pub const GRAPHITE_FACE: Rgba = Rgba::rgb(0x2A, 0x2A, 0x32);
    pub const GRAPHITE_MID: Rgba = Rgba::rgb(0x1C, 0x1C, 0x22);

    /// Glass ramp of the title bar buttons (white to grey).
    pub const GLASS_TOP: Rgba = Rgba::rgb(0xF4, 0xF4, 0xF8);
    pub const GLASS_BOTTOM: Rgba = Rgba::rgb(0x8A, 0x8A, 0x98);
    pub const PINK_HOT_TOP: Rgba = Rgba::rgb(0xFF, 0x8F, 0xB3);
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
    pub ink: Rgba,
    pub white: Rgba,
    /// Window background.
    pub window: Rgba,
    /// Top and bottom of bars (menu bar, tab strip, list headers).
    pub chrome_top: Rgba,
    pub chrome_bottom: Rgba,
    /// Raised panel inside a window (tab pages, group boxes).
    pub panel: Rgba,
    /// Background of sunken areas: fields, lists, tracks.
    pub field: Rgba,
    /// Every second row of a list.
    pub field_alt: Rgba,
    /// Outline of every control, like the ink contour of the frames.
    pub outline: Rgba,
    /// Outline of a well (field, check box) under the pointer.
    pub outline_hover: Rgba,
    /// Light and dark lines of bevels and etched separators.
    pub bevel_light: Rgba,
    pub bevel_dark: Rgba,
    /// Graphite ramp of raised plastic (buttons, thumbs, menu headers).
    pub raised_top: Rgba,
    pub raised_mid: Rgba,
    pub raised_bottom: Rgba,
    /// Glass ramp of knobs (slider, switch), as on the title bar buttons.
    pub glass_top: Rgba,
    pub glass_mid: Rgba,
    pub glass_bottom: Rgba,
    pub text: Rgba,
    pub text_dim: Rgba,
    pub text_disabled: Rgba,
    /// Text on glass knobs.
    pub text_on_glass: Rgba,
    pub selection_text: Rgba,
    /// Selection in a widget without keyboard focus.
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
            ink: INK,
            white: WHITE,
            window: Rgba::rgb(0x22, 0x22, 0x29),
            chrome_top: GRAPHITE_TOP,
            chrome_bottom: Rgba::rgb(0x24, 0x24, 0x2B),
            panel: GRAPHITE_FACE,
            field: Rgba::rgb(0x13, 0x13, 0x18),
            field_alt: Rgba::rgb(0x18, 0x18, 0x1E),
            outline: INK,
            outline_hover: GRAY,
            bevel_light: GRAPHITE_LIGHT,
            bevel_dark: Rgba::rgb(0x0F, 0x0F, 0x13),
            raised_top: Rgba::rgb(0x52, 0x52, 0x5E),
            raised_mid: GRAPHITE_TOP,
            raised_bottom: Rgba::rgb(0x22, 0x22, 0x29),
            glass_top: GLASS_TOP,
            glass_mid: LIGHT_GRAY,
            glass_bottom: GLASS_BOTTOM,
            text: Rgba::rgb(0xF2, 0xF2, 0xF6),
            text_dim: Rgba::rgb(0x9A, 0x9A, 0xA8),
            text_disabled: Rgba::rgb(0x5E, 0x5E, 0x6C),
            text_on_glass: INK,
            selection_text: WHITE,
            selection_inactive: GRAPHITE_LIGHT,
            focus: PINK,
            hover: Rgba::rgb(0x2E, 0x2E, 0x37),
            tooltip: Rgba::rgb(0x16, 0x16, 0x1B),
            shadow: Rgba::rgb(0x00, 0x00, 0x00),
        }
    }
}

impl Palette {
    pub fn in_tone(tone: Tone) -> Self {
        let mut p = Self::default();
        if tone == Tone::Classic {
            return p;
        }
        for surface in [
            &mut p.window,
            &mut p.chrome_top,
            &mut p.chrome_bottom,
            &mut p.panel,
            &mut p.field,
            &mut p.field_alt,
            &mut p.bevel_light,
            &mut p.bevel_dark,
            &mut p.raised_top,
            &mut p.raised_mid,
            &mut p.raised_bottom,
            &mut p.selection_inactive,
            &mut p.hover,
            &mut p.tooltip,
        ] {
            *surface = tone.shade(*surface);
        }
        // Dark outlines are lost on black.
        p.ink = Rgba::rgb(0, 0, 0);
        p.outline = Rgba::rgb(0x30, 0x30, 0x38);
        p.field_alt = Rgba::rgb(0x0A, 0x0A, 0x0C);
        p.hover = Rgba::rgb(0x16, 0x16, 0x1A);
        if tone == Tone::Contrast {
            p.field_alt = Rgba::rgb(0, 0, 0);
            p.outline = Rgba::rgb(0xD8, 0xD8, 0xE0);
            p.outline_hover = colors::WHITE;
            p.bevel_light = Rgba::rgb(0x70, 0x70, 0x7C);
            p.hover = Rgba::rgb(0x30, 0x30, 0x38);
            p.selection_inactive = Rgba::rgb(0x50, 0x50, 0x5C);
            p.text = colors::WHITE;
            p.text_dim = Rgba::rgb(0xE4, 0xE4, 0xEC);
            p.text_disabled = Rgba::rgb(0xA0, 0xA0, 0xAE);
            p.glass_top = colors::WHITE;
            p.glass_mid = colors::WHITE;
            p.glass_bottom = p.outline;
        }
        p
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
    /// Smallest width of a push button, so button rows line up.
    pub button_min_width: f32,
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
    /// Height of the pink line on the selected tab, like the accent line of
    /// the active title bar.
    pub accent_line: f32,
    pub splitter: f32,
    pub icon_small: f32,
    pub icon_large: f32,
    pub grid_cell_width: f32,
    pub grid_cell_height: f32,
    /// Pixels scrolled per wheel step.
    pub wheel_step: f32,
    pub shadow: f32,
    pub spinner: f32,
    /// Pointer travel before a press turns into a drag.
    pub drag_threshold: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            grid: 4.0,
            radius: 4.0,
            radius_large: 6.0,
            control_height: 24.0,
            control_padding: 12.0,
            button_min_width: 80.0,
            padding: 12.0,
            spacing: 8.0,
            spacing_small: 4.0,
            row_height: 24.0,
            indent: 16.0,
            scrollbar: 16.0,
            focus_width: 2.0,
            focus_gap: 1.0,
            check_size: 16.0,
            switch_width: 40.0,
            switch_height: 20.0,
            slider_thumb: 16.0,
            slider_track: 8.0,
            progress_height: 16.0,
            menu_bar_height: 24.0,
            menu_item_height: 24.0,
            menu_min_width: 160.0,
            tab_height: 28.0,
            accent_line: 2.0,
            splitter: 8.0,
            icon_small: 16.0,
            icon_large: 48.0,
            grid_cell_width: 96.0,
            grid_cell_height: 96.0,
            wheel_step: 48.0,
            shadow: 4.0,
            spinner: 32.0,
            drag_threshold: 4.0,
        }
    }
}

impl Metrics {
    /// Space a focus ring needs outside of a widget.
    pub fn focus_outset(&self) -> f32 {
        self.focus_width + self.focus_gap
    }

    /// Margin around a widget that its painting may touch (focus ring,
    /// shadows); used to size damage rectangles.
    pub fn paint_outset(&self) -> f32 {
        self.focus_outset().max(self.shadow) + 1.0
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
        // 10.5 pt at 96 dpi, like the window titles.
        let size = 14.0;
        Self {
            ui: FontSpec::ui(size),
            ui_bold: FontSpec::ui_semibold(size),
            small: FontSpec::ui(12.0),
            heading: FontSpec::display(17.0, true),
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
            fast_ms: 120,
            slow_ms: 200,
        }
    }
}

/// Which plastic recipe a surface uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlasticKind {
    /// Graphite push buttons, combo boxes, scrollbar arrows.
    Button,
    /// Pink: default buttons, checked toggles, selected rows, progress.
    Accent,
    /// Light glass knobs, like the title bar buttons.
    Glass,
    /// Scrollbar thumbs: graphite, a little lighter than buttons.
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

/// Colours of one plastic surface: outline, three-stop body gradient, the
/// soft sheen on the upper half, the crisp gloss line along the top edge,
/// the dark line along the bottom edge and the text drawn on top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plastic {
    pub outline: Rgba,
    pub top: Rgba,
    pub mid: Rgba,
    pub bottom: Rgba,
    /// Alpha of the white sheen at the top and at the middle.
    pub sheen_top: u8,
    pub sheen_bottom: u8,
    /// Alpha of the white gloss line inside the top edge.
    pub gloss_line: u8,
    /// Dark line inside the bottom edge; alpha 0 for none.
    pub shade_line: Rgba,
    pub text: Rgba,
    pub text_shadow: Option<Rgba>,
    /// Pressed plastic is drawn sunk in: content shifts down one pixel.
    pub sunk: bool,
}

/// Colours of a selected row, see [`Theme::row_selection`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowSelection {
    /// Flat body, already mixed over the row background.
    pub fill: Rgba,
    /// Hairline rim around a run of selected rows.
    pub rim: Rgba,
    /// Gloss line inside the top of a run.
    pub gloss: Rgba,
    pub text: Rgba,
    pub text_shadow: Option<Rgba>,
}

/// How dark the surfaces are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tone {
    /// Graphite.
    #[default]
    Classic,
    /// Black, with hints of graphite: pixels of OLED screens stay dark.
    Oled,
    /// Black, with bright outlines.
    Contrast,
}

impl Tone {
    /// A colour of the graphite surfaces as this tone shows it. Greys up to
    /// that of a window turn black, darker ones than the middle get darker,
    /// and everything bright stays.
    pub fn shade(self, c: Rgba) -> Rgba {
        const BLACK: f32 = 30.0;
        const BRIGHT: f32 = 144.0;
        let light = f32::from(c.r.max(c.g).max(c.b));
        if self == Tone::Classic || light >= BRIGHT {
            return c;
        }
        let t = ((light - BLACK) / (BRIGHT - BLACK)).max(0.0);
        let wanted = match self {
            Tone::Contrast => 0.0,
            _ => BRIGHT * t.powf(1.6),
        };
        let part = |v: u8| (f32::from(v) * wanted / light.max(1.0)).round() as u8;
        Rgba {
            r: part(c.r),
            g: part(c.g),
            b: part(c.b),
            a: c.a,
        }
    }
}

/// The complete look of the kit.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Theme {
    pub tone: Tone,
    pub palette: Palette,
    pub metrics: Metrics,
    pub fonts: Fonts,
    pub animation: Animation,
    /// Longest time between the clicks of a double click; zero for the
    /// usual one.
    pub double_click: std::time::Duration,
    /// Read aloud what has the focus.
    pub speak: bool,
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
            ThemeError::Syntax(e) => f.write_str(&tr!("Syntaxfehler: {e}", e = e)),
            ThemeError::UnknownSection(s) => {
                f.write_str(&tr!("unbekannter Abschnitt [{s}]", s = s))
            }
            ThemeError::UnknownKey(k) => f.write_str(&tr!("unbekannter Schlüssel {k}", k = k)),
            ThemeError::BadValue(k) => f.write_str(&tr!("ungültiger Wert für {k}", k = k)),
        }
    }
}

impl std::error::Error for ThemeError {}

impl Theme {
    /// The default theme in another tone.
    pub fn in_tone(tone: Tone) -> Self {
        Self {
            tone,
            palette: Palette::in_tone(tone),
            ..Self::default()
        }
    }

    /// A surface colour of the classic look in the tone of this theme.
    pub fn shade(&self, classic: Rgba) -> Rgba {
        self.tone.shade(classic)
    }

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
                theme.apply(section, key, value)?;
            }
        }
        Ok(theme)
    }

    fn apply(&mut self, section: &str, key: &str, value: &toml::Value) -> Result<(), ThemeError> {
        let name = format!("{section}.{key}");
        let bad = || ThemeError::BadValue(name.clone());
        let unknown = || ThemeError::UnknownKey(name.clone());
        match section {
            "palette" => {
                let slot = self.palette.slot(key).ok_or_else(unknown)?;
                *slot = value.as_str().and_then(parse_color).ok_or_else(bad)?;
            }
            "metrics" => {
                let slot = self.metrics.slot(key).ok_or_else(unknown)?;
                let v = number(value).filter(|v| (0.0..=512.0).contains(v));
                *slot = v.ok_or_else(bad)?;
            }
            "fonts" => {
                let v = number(value).filter(|v| (6.0..=72.0).contains(v));
                let v = v.ok_or_else(bad)?;
                let f = &mut self.fonts;
                match key {
                    "size" => {
                        f.ui.size = v;
                        f.ui_bold.size = v;
                        f.mono.size = v;
                    }
                    "small" => f.small.size = v,
                    "heading" => f.heading.size = v,
                    _ => return Err(unknown()),
                }
            }
            "animation" => match key {
                "enabled" => self.animation.enabled = value.as_bool().ok_or_else(bad)?,
                "fast_ms" | "slow_ms" => {
                    let v = value
                        .as_integer()
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|v| *v <= 2000)
                        .ok_or_else(bad)?;
                    if key == "fast_ms" {
                        self.animation.fast_ms = v;
                    } else {
                        self.animation.slow_ms = v;
                    }
                }
                _ => return Err(unknown()),
            },
            _ => return Err(ThemeError::UnknownSection(section.to_owned())),
        }
        Ok(())
    }

    /// Colours of a plastic surface in the given state.
    pub fn plastic(&self, kind: PlasticKind, state: VisualState) -> Plastic {
        let p = &self.palette;
        let mut s = match kind {
            PlasticKind::Button => Plastic {
                outline: p.outline,
                top: p.raised_top,
                mid: p.raised_mid,
                bottom: p.raised_bottom,
                sheen_top: 44,
                sheen_bottom: 0,
                gloss_line: 96,
                shade_line: p.ink.with_alpha(0),
                text: p.text,
                text_shadow: Some(p.ink.with_alpha(200)),
                sunk: false,
            },
            PlasticKind::Accent => Plastic {
                outline: p.wine,
                top: colors::PINK_HOT_TOP,
                mid: p.pink,
                bottom: p.pink_dark,
                sheen_top: 110,
                sheen_bottom: 24,
                gloss_line: 150,
                shade_line: p.wine.with_alpha(110),
                text: p.white,
                text_shadow: Some(p.wine.with_alpha(190)),
                sunk: false,
            },
            PlasticKind::Glass => Plastic {
                outline: p.outline,
                top: p.glass_top,
                mid: p.glass_mid,
                bottom: p.glass_bottom,
                sheen_top: 130,
                sheen_bottom: 30,
                gloss_line: 0,
                shade_line: p.ink.with_alpha(60),
                text: p.text_on_glass,
                text_shadow: Some(p.white.with_alpha(140)),
                sunk: false,
            },
            PlasticKind::Thumb => Plastic {
                outline: p.outline,
                top: p.raised_top.mix(p.white, 0.08),
                mid: p.bevel_light,
                bottom: p.raised_mid,
                sheen_top: 52,
                sheen_bottom: 0,
                gloss_line: 110,
                shade_line: p.ink.with_alpha(0),
                text: p.text,
                text_shadow: None,
                sunk: false,
            },
        };
        let h = state.hover.clamp(0.0, 1.0);
        if h > 0.0 && !state.disabled {
            let lift = if kind == PlasticKind::Glass { 0.3 } else { 0.2 };
            s.top = s.top.mix(p.white, h * lift);
            s.mid = s.mid.mix(p.white, h * lift * 0.8);
            s.bottom = s.bottom.mix(p.white, h * lift * 0.5);
        }
        if state.pressed && !state.disabled {
            // Lit from below and darker: the plastic sinks into the surface.
            let (top, bottom) = (s.top, s.bottom);
            s.top = bottom.mix(p.ink, 0.25);
            s.mid = s.mid.mix(p.ink, 0.2);
            s.bottom = top.mix(p.ink, 0.15);
            s.sheen_top = 0;
            s.sheen_bottom = 0;
            s.gloss_line = 0;
            s.shade_line = p.ink.with_alpha(0);
            s.sunk = true;
        }
        if state.disabled {
            let flat = |c: Rgba| c.mix(p.window, 0.65);
            s.outline = s.outline.mix(p.window, 0.35);
            s.top = flat(s.top);
            s.mid = flat(s.mid);
            s.bottom = flat(s.bottom);
            s.sheen_top /= 3;
            s.sheen_bottom /= 3;
            s.gloss_line /= 3;
            s.shade_line = s.shade_line.fade(0.3);
            s.text = p.text_disabled;
            s.text_shadow = None;
        }
        s
    }

    /// Plastic of a selected row or item. Without the keyboard focus the
    /// selection turns graphite so only one pink spot draws the eye.
    pub fn selection(&self, focused: bool) -> Plastic {
        let p = &self.palette;
        if focused {
            Plastic {
                outline: p.wine,
                top: p.pink,
                mid: p.pink.mix(p.pink_dark, 0.55),
                bottom: p.pink_dark,
                sheen_top: 70,
                sheen_bottom: 0,
                gloss_line: 120,
                shade_line: p.wine.with_alpha(120),
                text: p.selection_text,
                text_shadow: Some(p.wine.with_alpha(160)),
                sunk: false,
            }
        } else {
            Plastic {
                outline: p.outline,
                top: p.selection_inactive.mix(p.white, 0.08),
                mid: p.selection_inactive,
                bottom: p.raised_mid,
                sheen_top: 36,
                sheen_bottom: 0,
                gloss_line: 70,
                shade_line: p.ink.with_alpha(0),
                text: p.text,
                text_shadow: Some(p.ink.with_alpha(160)),
                sunk: false,
            }
        }
    }

    /// Look of selected rows and items in lists, trees and icon grids: a
    /// dark glass pane tinted pink, with a thin pink rim and a fine gloss
    /// line on top, so pink stays an accent instead of a filled area. A
    /// widget without the keyboard focus keeps a fainter tint; in a window
    /// without focus the selection turns graphite.
    pub fn row_selection(&self, focused: bool, window_active: bool) -> RowSelection {
        let p = &self.palette;
        let base = p.field;
        let (tint, rim, gloss) = if !window_active {
            (
                base.mix(p.selection_inactive, 0.55),
                p.white.with_alpha(34),
                26,
            )
        } else if focused {
            (base.mix(p.pink, 0.25), p.pink.with_alpha(153), 46)
        } else {
            (base.mix(p.pink, 0.12), p.pink.with_alpha(64), 26)
        };
        RowSelection {
            fill: tint,
            rim,
            gloss: p.white.with_alpha(gloss),
            text: p.selection_text,
            text_shadow: Some(p.ink.with_alpha(170)),
        }
    }

    /// Vertical gradient of bars: menu bar, tab strip, list headers.
    pub fn chrome_stops(&self) -> [(f32, Rgba); 2] {
        [
            (0.0, self.palette.chrome_top),
            (1.0, self.palette.chrome_bottom),
        ]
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
            "ink" => &mut self.ink,
            "white" => &mut self.white,
            "window" => &mut self.window,
            "chrome_top" => &mut self.chrome_top,
            "chrome_bottom" => &mut self.chrome_bottom,
            "panel" => &mut self.panel,
            "field" => &mut self.field,
            "field_alt" => &mut self.field_alt,
            "outline" => &mut self.outline,
            "bevel_light" => &mut self.bevel_light,
            "bevel_dark" => &mut self.bevel_dark,
            "raised_top" => &mut self.raised_top,
            "raised_mid" => &mut self.raised_mid,
            "raised_bottom" => &mut self.raised_bottom,
            "glass_top" => &mut self.glass_top,
            "glass_mid" => &mut self.glass_mid,
            "glass_bottom" => &mut self.glass_bottom,
            "text" => &mut self.text,
            "text_dim" => &mut self.text_dim,
            "text_disabled" => &mut self.text_disabled,
            "text_on_glass" => &mut self.text_on_glass,
            "selection_text" => &mut self.selection_text,
            "selection_inactive" => &mut self.selection_inactive,
            "outline_hover" => &mut self.outline_hover,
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
            "button_min_width" => &mut self.button_min_width,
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
            "accent_line" => &mut self.accent_line,
            "splitter" => &mut self.splitter,
            "icon_small" => &mut self.icon_small,
            "icon_large" => &mut self.icon_large,
            "grid_cell_width" => &mut self.grid_cell_width,
            "grid_cell_height" => &mut self.grid_cell_height,
            "wheel_step" => &mut self.wheel_step,
            "shadow" => &mut self.shadow,
            "spinner" => &mut self.spinner,
            "drag_threshold" => &mut self.drag_threshold,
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
        assert_eq!(colors::PINK.fade(0.5).a, 128);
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
    fn oled_is_black_and_keeps_what_is_bright() {
        let t = Theme::in_tone(Tone::Oled);
        let d = Theme::default();
        assert!(t.palette.window.r <= 4 && t.palette.field.r == 0);
        assert_eq!(t.palette.text, d.palette.text);
        assert_eq!(t.palette.pink, d.palette.pink);
        assert!(t.palette.raised_top.r > t.palette.raised_mid.r);
        assert!(t.palette.raised_top.r < d.palette.raised_top.r);
        // Greys keep their order.
        let grey = |v| t.shade(Rgba::rgb(v, v, v)).r;
        assert!((1..=255u8).all(|v| grey(v) >= grey(v - 1)));
        assert_eq!(d.shade(Rgba::rgb(9, 8, 7)), Rgba::rgb(9, 8, 7));
    }

    #[test]
    fn default_theme_is_dark_with_pink_accent() {
        let t = Theme::default();
        let p = &t.palette;
        assert_eq!(p.focus, colors::PINK);
        let luma = |c: Rgba| u32::from(c.r) + u32::from(c.g) + u32::from(c.b);
        assert!(luma(p.window) < luma(p.text) / 4);
        assert!(luma(p.field) < luma(p.window));
        assert!(luma(p.raised_top) > luma(p.raised_bottom));
    }

    #[test]
    fn default_metrics_are_on_grid() {
        let m = Metrics::default();
        for v in [
            m.radius,
            m.control_height,
            m.control_padding,
            m.button_min_width,
            m.padding,
            m.spacing,
            m.spacing_small,
            m.row_height,
            m.indent,
            m.scrollbar,
            m.check_size,
            m.switch_width,
            m.switch_height,
            m.slider_thumb,
            m.slider_track,
            m.progress_height,
            m.menu_bar_height,
            m.menu_item_height,
            m.menu_min_width,
            m.tab_height,
            m.splitter,
            m.icon_small,
            m.icon_large,
            m.grid_cell_width,
            m.grid_cell_height,
            m.spinner,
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
        let state = |hover, pressed, disabled| VisualState {
            hover,
            pressed,
            disabled,
        };
        for kind in [
            PlasticKind::Button,
            PlasticKind::Accent,
            PlasticKind::Glass,
            PlasticKind::Thumb,
        ] {
            let normal = t.plastic(kind, state(0.0, false, false));
            let hover = t.plastic(kind, state(1.0, false, false));
            let pressed = t.plastic(kind, state(0.0, true, false));
            let disabled = t.plastic(kind, state(0.0, false, true));
            assert_ne!(normal, hover, "{kind:?}");
            assert_ne!(normal, pressed, "{kind:?}");
            assert!(pressed.sunk && !normal.sunk);
            assert!(pressed.top.g <= normal.bottom.g, "{kind:?}");
            assert_eq!(disabled.text, t.palette.text_disabled);
        }
        assert_ne!(t.selection(true), t.selection(false));
        let (focused, idle, inactive) = (
            t.row_selection(true, true),
            t.row_selection(false, true),
            t.row_selection(true, false),
        );
        assert_ne!(focused, idle);
        assert_ne!(focused, inactive);
        // Pink is an accent: the body stays dark, the rim carries the pink.
        let lum = |c: Rgba| u32::from(c.r) + u32::from(c.g) + u32::from(c.b);
        assert!(lum(focused.fill) < lum(t.palette.pink) / 2);
        assert_eq!(focused.rim.a, 153);
        assert_eq!(inactive.rim.r, inactive.rim.g);
    }
}

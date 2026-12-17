// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Colours and metrics of the window frames (see docs/DESIGN.md).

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

    /// Premultiplied `[r, g, b, a]` floats, as used by clear colours.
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

/// Brand colours from `farben.css` of PinkStarOS and the derived greys.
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
    pub const GRAPHITE_MID: Rgba = Rgba::rgb(0x1C, 0x1C, 0x22);
    pub const GRAPHITE_FACE: Rgba = Rgba::rgb(0x2A, 0x2A, 0x32);

    /// Flat mid grey ramp of inactive title bars and frames.
    pub const INACTIVE_LIGHT: Rgba = Rgba::rgb(0x9A, 0x9A, 0xA8);
    pub const INACTIVE_TOP: Rgba = Rgba::rgb(0x80, 0x80, 0x8E);
    pub const INACTIVE_MID: Rgba = GRAY;
    pub const INACTIVE_BOTTOM: Rgba = Rgba::rgb(0x5C, 0x5C, 0x6A);
    pub const INACTIVE_SHADOW: Rgba = Rgba::rgb(0x50, 0x50, 0x5C);
    pub const INACTIVE_TEXT: Rgba = LIGHT_GRAY;

    /// Dark plastic title bar buttons.
    pub const BUTTON_TOP: Rgba = Rgba::rgb(0x5A, 0x5A, 0x68);
    pub const BUTTON_BOTTOM: Rgba = Rgba::rgb(0x14, 0x14, 0x1A);

    /// Glass button ramp (white to grey).
    pub const GLASS_TOP: Rgba = Rgba::rgb(0xF4, 0xF4, 0xF8);
    pub const GLASS_BOTTOM: Rgba = Rgba::rgb(0x8A, 0x8A, 0x98);
    pub const CLOSE_HOT_TOP: Rgba = Rgba::rgb(0xFF, 0x8F, 0xB3);
}

/// What the user chose about the look of the frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Look {
    pub accent: Rgba,
    /// Black instead of graphite.
    pub black: bool,
    /// Black surfaces with bright outlines.
    pub contrast: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            accent: colors::PINK,
            black: false,
            contrast: false,
        }
    }
}

impl Look {
    /// A colour of the graphite look the way the kit darkens it
    /// (`Tone::Oled` there).
    pub fn shade(&self, c: Rgba) -> Rgba {
        let light = f32::from(c.r.max(c.g).max(c.b));
        if !self.black || light >= 144.0 {
            return c;
        }
        let wanted = 144.0 * ((light - 30.0) / 114.0).max(0.0).powf(1.6);
        let part = |v: u8| (f32::from(v) * wanted / light.max(1.0)).round() as u8;
        Rgba {
            r: part(c.r),
            g: part(c.g),
            b: part(c.b),
            a: c.a,
        }
    }

    pub fn of(settings: &orbit_settings::DesktopSettings) -> Self {
        let c = settings.appearance.accent;
        Self {
            accent: Rgba::rgb(c.r, c.g, c.b),
            black: settings.appearance.theme == orbit_settings::ThemeChoice::Oled,
            contrast: settings.accessibility.high_contrast,
        }
    }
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
    /// App icon in the title bar and the space after it.
    pub const ICON_SIZE: i32 = 16;
    pub const ICON_GAP: i32 = 6;
    /// Pink accent line at the bottom of the active title bar.
    pub const ACCENT_LINE: i32 = 2;
    pub const GAP: i32 = 8;
    /// 10.5 pt at 96 dpi.
    pub const UI_FONT_PX: f32 = 14.0;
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
    fn metrics_follow_grid() {
        for value in [
            metrics::TITLEBAR_HEIGHT,
            metrics::BORDER,
            metrics::BUTTON_SIZE,
            metrics::BUTTON_SPACING,
            metrics::GAP,
            metrics::TITLE_INSET,
        ] {
            assert_eq!(value % metrics::GRID, 0, "{value} is off grid");
        }
    }

    #[test]
    fn premultiplied_clear_color() {
        assert_eq!(colors::WHITE.with_alpha(0).to_premultiplied_f32(), [0.0; 4]);
    }
}

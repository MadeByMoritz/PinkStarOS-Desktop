// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The look the user chose, for every program of the desktop: accent
//! colour, font size, contrast and animations. [`follow`] keeps a running
//! program in step with the settings.

use std::time::Duration;

use orbit_kit::theme::{Rgba, Theme, Tone};
use orbit_kit::wayland::{Error, Runtime};
use orbit_settings::{DesktopSettings, InputSettings, Rgb, Store, ThemeChoice};

pub fn rgba(c: Rgb) -> Rgba {
    Rgba::rgb(c.r, c.g, c.b)
}

/// How dark the surfaces are to be.
pub fn tone(settings: &DesktopSettings) -> Tone {
    if settings.accessibility.high_contrast {
        Tone::Contrast
    } else {
        match settings.appearance.theme {
            ThemeChoice::Classic => Tone::Classic,
            ThemeChoice::Oled => Tone::Oled,
        }
    }
}

/// The kit theme with the choices of the settings.
pub fn theme(settings: &DesktopSettings) -> Theme {
    let look = &settings.appearance;
    let tone = tone(settings);
    let mut t = Theme::in_tone(tone);
    let accent = rgba(look.accent);
    let black = Rgba::rgb(0, 0, 0);
    let p = &mut t.palette;
    p.pink = accent;
    p.pink_light = accent.mix(p.white, 0.65);
    p.pink_dark = accent.mix(black, 0.25);
    p.wine = accent.mix(black, 0.55);
    // On black the light tint of the accent stands out more than the
    // accent itself.
    p.focus = if tone == Tone::Contrast {
        p.pink_light
    } else {
        accent
    };
    let f = look.font_scale.clamp(0.5, 3.0) as f32;
    for font in [
        &mut t.fonts.ui,
        &mut t.fonts.ui_bold,
        &mut t.fonts.small,
        &mut t.fonts.heading,
        &mut t.fonts.mono,
    ] {
        font.size = (font.size * f * 2.0).round() / 2.0;
    }
    t.animation.enabled = look.animations;
    t.speak = settings.accessibility.screen_reader;
    t
}

/// [`theme`] for the settings in `store`, with the double click of the mouse.
pub fn current(store: &Store) -> Theme {
    let mut t = theme(&store.load::<DesktopSettings>().value);
    let ms = store.load::<InputSettings>().value.pointer.double_click_ms;
    t.double_click = Duration::from_millis(u64::from(ms));
    t
}

/// Gives the program the look of the settings and follows every change of
/// them. `adapt` has the last word, for surfaces with a look of their own.
pub fn follow(rt: &mut Runtime, adapt: impl Fn(Theme) -> Theme + 'static) -> Result<(), Error> {
    let store = Store::from_env();
    rt.set_theme(adapt(current(&store)));
    match store.watch() {
        Ok(watcher) => {
            rt.add_fd(watcher, move |rt, w| {
                if w.dispatch().is_empty() {
                    return;
                }
                let next = adapt(current(&store));
                if *rt.theme() != next {
                    rt.set_theme(next);
                }
            })?;
        }
        Err(e) => tracing::warn!("settings are not watched: {e}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contrast of two colours as WCAG defines it.
    fn contrast(a: Rgba, b: Rgba) -> f64 {
        let light = |c: Rgba| {
            let part = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
        };
        let (a, b) = (light(a) + 0.05, light(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn default_settings_keep_the_kit_theme() {
        let t = theme(&DesktopSettings::default());
        let d = Theme::default();
        assert_eq!(t.palette.pink, d.palette.pink);
        assert_eq!(t.palette.window, d.palette.window);
        assert_eq!(t.fonts.ui, d.fonts.ui);
    }

    #[test]
    fn accent_and_font_size_change_the_theme() {
        let mut s = DesktopSettings::default();
        s.appearance.accent = Rgb::new(0x3D, 0x8B, 0xFF);
        s.appearance.font_scale = 1.25;
        s.appearance.animations = false;
        let t = theme(&s);
        assert_eq!(t.palette.pink, Rgba::rgb(0x3D, 0x8B, 0xFF));
        assert_eq!(t.palette.focus, t.palette.pink);
        assert!(t.fonts.ui.size > Theme::default().fonts.ui.size);
        assert!(!t.animation.enabled);
    }

    #[test]
    fn high_contrast_is_easy_to_read() {
        let mut s = DesktopSettings::default();
        s.accessibility.high_contrast = true;
        let p = theme(&s).palette;
        for surface in [p.window, p.panel, p.field, p.raised_top, p.tooltip] {
            assert!(contrast(p.text, surface) >= 15.0);
            assert!(contrast(p.text_dim, surface) >= 7.0);
            assert!(contrast(p.text_disabled, surface) >= 4.5);
            assert!(contrast(p.outline, surface) >= 7.0);
            assert!(contrast(p.focus, surface) >= 7.0);
        }
    }
}

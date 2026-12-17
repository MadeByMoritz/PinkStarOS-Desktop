// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the keys of the configured layouts write, from the same data of
//! xkb the compositor uses.

use std::collections::HashMap;

use orbit_settings::Keyboard;
use xkbcommon::xkb;

/// Codes of xkb lie this far above those of the kernel.
const OFFSET: u32 = 8;
/// Plain, with Shift, with AltGr, with both.
pub const LEVELS: usize = 4;
const MAIN_KEYS: std::ops::RangeInclusive<u32> = 2..=86;

#[derive(Debug, Clone, Default)]
pub struct Legends {
    layouts: Vec<HashMap<u32, [String; LEVELS]>>,
}

impl Legends {
    pub fn new(keyboard: &Keyboard) -> Self {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            &keyboard.xkb_layout(),
            &keyboard.xkb_variant(),
            (!keyboard.options.is_empty()).then(|| keyboard.options.clone()),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
        let Some(keymap) = keymap else {
            tracing::warn!("the layouts of the keyboard are unknown to xkb");
            return Self::default();
        };
        let layouts = (0..keymap.num_layouts())
            .map(|layout| {
                MAIN_KEYS
                    .map(|code| {
                        let levels = std::array::from_fn(|level| {
                            keymap
                                .key_get_syms_by_level((code + OFFSET).into(), layout, level as u32)
                                .first()
                                .map(|sym| legend(*sym))
                                .unwrap_or_default()
                        });
                        (code, levels)
                    })
                    .collect()
            })
            .collect();
        Self { layouts }
    }

    pub fn count(&self) -> usize {
        self.layouts.len()
    }

    /// What `code` writes; empty for keys that write nothing.
    pub fn get(&self, layout: usize, code: u32, level: usize) -> &str {
        self.layouts
            .get(layout)
            .or(self.layouts.first())
            .and_then(|l| l.get(&code))
            .and_then(|levels| levels.get(level))
            .map_or("", String::as_str)
    }
}

/// The sign of a symbol; that of an accent waiting for its letter is the
/// accent itself.
fn legend(sym: xkb::Keysym) -> String {
    let text = xkb::keysym_to_utf8(sym);
    let text = text.trim_end_matches('\0');
    if text.chars().all(|c| !c.is_control() && c != ' ') && !text.is_empty() {
        return text.to_owned();
    }
    let name = xkb::keysym_get_name(sym);
    let accent = match name.strip_prefix("dead_") {
        Some("circumflex") => "^",
        Some("acute") => "´",
        Some("grave") => "`",
        Some("tilde") => "~",
        Some("diaeresis") => "¨",
        Some("caron") => "ˇ",
        Some("cedilla") => "¸",
        Some("macron") => "¯",
        Some("breve") => "˘",
        Some("abovedot") => "˙",
        Some("abovering") => "°",
        Some("doubleacute") => "˝",
        Some("ogonek") => "˛",
        Some("belowdot") => "\u{a0}̣",
        Some("stroke") => "/",
        Some("greek") => "µ",
        _ => "",
    };
    accent.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyboard(layouts: &[&str]) -> Keyboard {
        Keyboard {
            layouts: layouts.iter().map(|l| (*l).to_owned()).collect(),
            ..Keyboard::default()
        }
    }

    #[test]
    fn german_and_american_keys() {
        let l = Legends::new(&keyboard(&["de", "us"]));
        assert_eq!(l.count(), 2);
        // The key left of X: Y here, Z there.
        assert_eq!(l.get(0, 44, 0), "y");
        assert_eq!(l.get(1, 44, 1), "Z");
        // Q with AltGr is the at sign, and the accent key shows one.
        assert_eq!(l.get(0, 16, 2), "@");
        assert_eq!(l.get(0, 13, 0), "´");
        assert_eq!(l.get(0, 28, 0), "", "Return writes nothing");
        assert_eq!(l.get(7, 30, 0), "a", "an unknown layout is the first");
    }
}

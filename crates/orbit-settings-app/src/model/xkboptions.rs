// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Choices among the XKB options, which the settings keep as one line like
//! `compose:ralt,caps:escape`. A choice replaces the others of its kind and
//! leaves everything else in the line alone.

use orbit_i18n::{mark, tr};

/// Options that exclude each other, the first one standing for none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// What the options of this choice start with.
    prefixes: &'static [&'static str],
    values: &'static [(&'static str, &'static str)],
}

/// The key that begins a composed character.
pub const COMPOSE: Choice = Choice {
    prefixes: &["compose:"],
    values: &[
        ("", mark("Keine")),
        ("compose:ralt", mark("Alt rechts")),
        ("compose:rctrl", mark("Strg rechts")),
        ("compose:rwin", mark("Super rechts")),
        ("compose:menu", mark("Menütaste")),
        ("compose:caps", mark("Feststelltaste")),
        ("compose:prsc", mark("Druck")),
        ("compose:ins", mark("Einfg")),
    ],
};

/// What Caps Lock does.
pub const CAPS: Choice = Choice {
    prefixes: &["caps:", "ctrl:"],
    values: &[
        ("", mark("Großschreibung feststellen")),
        ("ctrl:nocaps", mark("Wie Strg")),
        ("caps:escape", mark("Wie Esc")),
        ("caps:backspace", mark("Wie Rücktaste")),
        ("caps:super", mark("Wie Super")),
        ("ctrl:swapcaps", mark("Mit Strg links tauschen")),
        ("caps:none", mark("Nichts")),
    ],
};

/// The keys that switch between the layouts.
pub const SWITCH: Choice = Choice {
    prefixes: &["grp:"],
    values: &[
        ("", mark("Keine")),
        ("grp:win_space_toggle", mark("Super + Leertaste")),
        ("grp:alt_shift_toggle", mark("Alt + Umschalt")),
        ("grp:ctrl_shift_toggle", mark("Strg + Umschalt")),
        ("grp:ctrl_alt_toggle", mark("Strg + Alt")),
        ("grp:caps_toggle", mark("Feststelltaste")),
        ("grp:menu_toggle", mark("Menütaste")),
        ("grp:rctrl_toggle", mark("Strg rechts")),
    ],
};

fn parts(line: &str) -> impl Iterator<Item = &str> {
    line.split(',').map(str::trim).filter(|p| !p.is_empty())
}

impl Choice {
    /// Names of the values in the user's language.
    pub fn labels(&self) -> Vec<&'static str> {
        self.values.iter().map(|(_, name)| tr(name)).collect()
    }

    fn owns(&self, option: &str) -> bool {
        self.prefixes.iter().any(|p| option.starts_with(p))
    }

    /// The value in effect; `None` for one this list does not know.
    pub fn index(&self, line: &str) -> Option<usize> {
        match parts(line).find(|p| self.owns(p)) {
            None => Some(0),
            Some(option) => self.values.iter().position(|(v, _)| *v == option),
        }
    }

    /// The line with value `index` in place of what was chosen before.
    pub fn set(&self, line: &str, index: usize) -> String {
        let value = self.values.get(index).map_or("", |(v, _)| v);
        parts(line)
            .filter(|p| !self.owns(p))
            .chain(Some(value).filter(|v| !v.is_empty()))
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_replaces_its_own_kind_only() {
        let line = "terminate:ctrl_alt_bksp, compose:ralt";
        assert_eq!(COMPOSE.index(line), Some(1));
        assert_eq!(CAPS.index(line), Some(0));
        let line = CAPS.set(line, 2);
        assert_eq!(line, "terminate:ctrl_alt_bksp,compose:ralt,caps:escape");
        let line = CAPS.set(&line, 1);
        assert_eq!(line, "terminate:ctrl_alt_bksp,compose:ralt,ctrl:nocaps");
        assert_eq!(COMPOSE.set(&line, 0), "terminate:ctrl_alt_bksp,ctrl:nocaps");
        assert_eq!(SWITCH.index("grp:lalt_toggle"), None);
        assert_eq!(SWITCH.set("grp:lalt_toggle", 0), "");
    }

    #[test]
    fn the_system_knows_every_option() {
        let Ok(rules) = std::fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst") else {
            return;
        };
        for choice in [COMPOSE, CAPS, SWITCH] {
            for (value, _) in choice.values.iter().filter(|(v, _)| !v.is_empty()) {
                assert!(
                    rules.split_whitespace().any(|w| w == *value),
                    "{value} is no XKB option"
                );
            }
        }
    }
}

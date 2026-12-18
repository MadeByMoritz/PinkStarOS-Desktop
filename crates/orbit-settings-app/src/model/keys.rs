// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Names of keys as the compositor's key bindings spell them (XKB keysym
//! names), and their labels.

use orbit_i18n::{mark, tr};

/// XKB names of the printable ASCII keys that are not letters or digits.
const PUNCTUATION: &[(char, &str)] = &[
    (' ', "space"),
    ('!', "exclam"),
    ('"', "quotedbl"),
    ('#', "numbersign"),
    ('$', "dollar"),
    ('%', "percent"),
    ('&', "ampersand"),
    ('\'', "apostrophe"),
    ('(', "parenleft"),
    (')', "parenright"),
    ('*', "asterisk"),
    ('+', "plus"),
    (',', "comma"),
    ('-', "minus"),
    ('.', "period"),
    ('/', "slash"),
    (':', "colon"),
    (';', "semicolon"),
    ('<', "less"),
    ('=', "equal"),
    ('>', "greater"),
    ('?', "question"),
    ('@', "at"),
    ('[', "bracketleft"),
    ('\\', "backslash"),
    (']', "bracketright"),
    ('^', "asciicircum"),
    ('_', "underscore"),
    ('`', "grave"),
    ('{', "braceleft"),
    ('|', "bar"),
    ('}', "braceright"),
    ('~', "asciitilde"),
    ('ä', "adiaeresis"),
    ('ö', "odiaeresis"),
    ('ü', "udiaeresis"),
    ('ß', "ssharp"),
    ('§', "section"),
    ('°', "degree"),
    ('´', "acute"),
];

/// Keysyms outside the character range.
const NAMED: &[(u32, &str, &str)] = &[
    (0xff08, "BackSpace", mark("Rücktaste")),
    (0xff09, "Tab", mark("Tab")),
    (0xff0d, "Return", mark("Eingabetaste")),
    (0xff13, "Pause", mark("Pause")),
    (0xff14, "Scroll_Lock", mark("Rollen")),
    (0xff1b, "Escape", mark("Esc")),
    (0xff50, "Home", mark("Pos1")),
    (0xff51, "Left", mark("Pfeil links")),
    (0xff52, "Up", mark("Pfeil oben")),
    (0xff53, "Right", mark("Pfeil rechts")),
    (0xff54, "Down", mark("Pfeil unten")),
    (0xff55, "Prior", mark("Bild auf")),
    (0xff56, "Next", mark("Bild ab")),
    (0xff57, "End", mark("Ende")),
    (0xff61, "Print", mark("Druck")),
    (0xff63, "Insert", mark("Einfg")),
    (0xff67, "Menu", mark("Menü")),
    (0xff8d, "KP_Enter", mark("Ziffernblock Eingabetaste")),
    (0xff95, "KP_Home", mark("Ziffernblock Pos1")),
    (0xff96, "KP_Left", mark("Ziffernblock Pfeil links")),
    (0xff97, "KP_Up", mark("Ziffernblock Pfeil oben")),
    (0xff98, "KP_Right", mark("Ziffernblock Pfeil rechts")),
    (0xff99, "KP_Down", mark("Ziffernblock Pfeil unten")),
    (0xff9a, "KP_Prior", mark("Ziffernblock Bild auf")),
    (0xff9b, "KP_Next", mark("Ziffernblock Bild ab")),
    (0xff9c, "KP_End", mark("Ziffernblock Ende")),
    (0xff9e, "KP_Insert", mark("Ziffernblock Einfg")),
    (0xff9f, "KP_Delete", mark("Ziffernblock Entf")),
    (0xffaa, "KP_Multiply", mark("Ziffernblock *")),
    (0xffab, "KP_Add", mark("Ziffernblock +")),
    (0xffad, "KP_Subtract", mark("Ziffernblock -")),
    (0xffaf, "KP_Divide", mark("Ziffernblock /")),
    (0xffff, "Delete", mark("Entf")),
    (0x1008ff02, "XF86MonBrightnessUp", mark("Helligkeit +")),
    (0x1008ff03, "XF86MonBrightnessDown", mark("Helligkeit -")),
    (0x1008ff11, "XF86AudioLowerVolume", mark("Leiser")),
    (0x1008ff12, "XF86AudioMute", mark("Ton aus")),
    (0x1008ff13, "XF86AudioRaiseVolume", mark("Lauter")),
    (0x1008ff14, "XF86AudioPlay", mark("Wiedergabe")),
    (0x1008ff15, "XF86AudioStop", mark("Stopp")),
    (0x1008ff16, "XF86AudioPrev", mark("Zurück")),
    (0x1008ff17, "XF86AudioNext", mark("Weiter")),
    (0x1008ff18, "XF86HomePage", mark("Startseite")),
    (0x1008ff19, "XF86Mail", mark("E-Mail")),
    (0x1008ff1b, "XF86Search", mark("Suche")),
    (0x1008ff1d, "XF86Calculator", mark("Rechner")),
    (0x1008ffb2, "XF86AudioMicMute", mark("Mikrofon aus")),
];

const F1: u32 = 0xffbe;
const KP_0: u32 = 0xffb0;

/// Shift, Control, Alt, Super, Meta, Hyper, AltGr and the lock keys: they
/// make up a combination but never end it.
pub fn is_modifier(sym: u32) -> bool {
    matches!(sym, 0xffe1..=0xffee | 0xfe01..=0xfe13)
}

/// The binding name of `sym`. Letters come in lower case because the
/// compositor matches the unshifted key.
pub fn name(sym: u32) -> Option<String> {
    if let Some((_, n, _)) = NAMED.iter().find(|(s, _, _)| *s == sym) {
        return Some((*n).to_owned());
    }
    if (F1..F1 + 24).contains(&sym) {
        return Some(format!("F{}", sym - F1 + 1));
    }
    if (KP_0..KP_0 + 10).contains(&sym) {
        return Some(format!("KP_{}", sym - KP_0));
    }
    let Some(c) = char::from_u32(sym) else {
        return orbit_settings::symbol_name(sym);
    };
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_lowercase().to_string());
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    PUNCTUATION
        .iter()
        .find(|(p, _)| *p == lower)
        .map(|(_, n)| (*n).to_owned())
        .or_else(|| orbit_settings::symbol_name(sym))
}

/// The key a shifted symbol of the number row comes from, for the layout
/// the keyboard uses; `None` when the symbol is no shifted digit there.
pub fn unshift_digit(layout: &str, sym: u32) -> Option<u32> {
    let row: &str = match layout {
        "de" | "at" | "ch" => "=!\"§$%&/()",
        "us" | "gb" => ")!@#$%^&*(",
        _ => return None,
    };
    let c = char::from_u32(sym)?;
    let pos = row.chars().position(|r| r == c)?;
    Some(u32::from(b'0') + pos as u32)
}

/// Canonical spelling of a key name read from a file: known names in
/// their XKB case, single characters in lower case, `Enter` as `Return`.
pub fn canonical(name: &str) -> String {
    if name.eq_ignore_ascii_case("enter") {
        return "Return".to_owned();
    }
    if name.chars().count() == 1 {
        return name.to_lowercase();
    }
    if let Some((_, n, _)) = NAMED.iter().find(|(_, n, _)| n.eq_ignore_ascii_case(name)) {
        return (*n).to_owned();
    }
    if let Some((_, n)) = PUNCTUATION
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(name))
    {
        return (*n).to_owned();
    }
    let upper = name.to_ascii_uppercase();
    if let Some(n) = upper.strip_prefix('F').and_then(|d| d.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return format!("F{n}");
        }
    }
    if let Some(n) = upper
        .strip_prefix("KP_")
        .and_then(|d| d.parse::<u32>().ok())
    {
        if n <= 9 {
            return format!("KP_{n}");
        }
    }
    name.to_owned()
}

/// How a key is shown to the user.
pub fn label(name: &str) -> String {
    if let Some((_, _, l)) = NAMED.iter().find(|(_, n, _)| *n == name) {
        return tr(l).to_owned();
    }
    if name == "space" {
        return tr("Leertaste").to_owned();
    }
    if let Some((c, _)) = PUNCTUATION.iter().find(|(_, n)| *n == name) {
        return c.to_uppercase().to_string();
    }
    if let Some(d) = name.strip_prefix("KP_") {
        return orbit_i18n::tr!("Ziffernblock {taste}", taste = d);
    }
    if name.chars().count() == 1 {
        return name.to_uppercase();
    }
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_letters_digits_and_specials() {
        assert_eq!(name(u32::from(b'Q')).as_deref(), Some("q"));
        assert_eq!(name(u32::from(b'7')).as_deref(), Some("7"));
        assert_eq!(name(0xff0d).as_deref(), Some("Return"));
        assert_eq!(name(0xffbe + 11).as_deref(), Some("F12"));
        assert_eq!(name(0xffb3).as_deref(), Some("KP_3"));
        assert_eq!(name(u32::from(b' ')).as_deref(), Some("space"));
        assert_eq!(name(0xe4).as_deref(), Some("adiaeresis"));
        assert_eq!(name(0xc4).as_deref(), Some("adiaeresis"));
        assert_eq!(name(0x1008ff13).as_deref(), Some("XF86AudioRaiseVolume"));
        assert_eq!(name(0x12345), None);
    }

    #[test]
    fn modifiers_are_recognised() {
        assert!(is_modifier(0xffe1));
        assert!(is_modifier(0xffeb));
        assert!(is_modifier(0xfe03));
        assert!(!is_modifier(0xff0d));
        assert!(!is_modifier(u32::from(b'a')));
    }

    #[test]
    fn shifted_digits_map_back_per_layout() {
        assert_eq!(unshift_digit("de", u32::from(b'!')), Some(u32::from(b'1')));
        assert_eq!(unshift_digit("de", u32::from(b'(')), Some(u32::from(b'8')));
        assert_eq!(unshift_digit("us", u32::from(b'(')), Some(u32::from(b'9')));
        assert_eq!(unshift_digit("de", u32::from(b'=')), Some(u32::from(b'0')));
        assert_eq!(unshift_digit("fr", u32::from(b'!')), None);
        assert_eq!(unshift_digit("de", u32::from(b'a')), None);
    }

    #[test]
    fn canonical_names_match_the_compositor() {
        assert_eq!(canonical("Enter"), "Return");
        assert_eq!(canonical("Q"), "q");
        assert_eq!(canonical("prior"), "Prior");
        assert_eq!(canonical("f5"), "F5");
        assert_eq!(canonical("kp_7"), "KP_7");
        assert_eq!(canonical("SPACE"), "space");
        assert_eq!(canonical("XF86Unknown"), "XF86Unknown");
    }

    #[test]
    fn labels_are_german() {
        assert_eq!(label("Return"), "Eingabetaste");
        assert_eq!(label("q"), "Q");
        assert_eq!(label("space"), "Leertaste");
        assert_eq!(label("comma"), ",");
        assert_eq!(label("KP_4"), "Ziffernblock 4");
        assert_eq!(label("F3"), "F3");
    }
}

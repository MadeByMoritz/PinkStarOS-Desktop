// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Reading aloud: which words describe what has the keyboard focus.
//!
//! A widget tells its [`Speech`]; [`crate::App`] compares it with what was
//! said last and collects the words for what is new. The Wayland backend
//! hands them to the speech service.

use orbit_i18n::tr;

/// What a widget says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Speech {
    /// Its own label. Without one the label next to it is read.
    pub name: String,
    /// Kind of the widget, like "Schalter".
    pub kind: &'static str,
    /// What the user changes: on or off, the value, the selected row.
    pub state: String,
    /// The state is text being edited: only the change of it is read.
    pub edited: bool,
}

impl Speech {
    pub fn new(name: &str, kind: &'static str, state: impl Into<String>) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            state: state.into(),
            edited: false,
        }
    }
}

/// The words for a switch or a box.
pub fn on_off(on: bool) -> &'static str {
    if on {
        tr("An")
    } else {
        tr("Aus")
    }
}

/// Joins what is there with pauses.
pub(crate) fn join<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let parts: Vec<&str> = parts
        .into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(", ")
}

/// What changed between two states of a text: the new piece, or what was
/// taken away.
pub(crate) fn change(old: &str, new: &str) -> String {
    let start = old
        .char_indices()
        .zip(new.chars())
        .find(|((_, a), b)| a != b)
        .map_or(old.len().min(new.len()), |((i, _), _)| i);
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let end: usize = old_rest
        .chars()
        .rev()
        .zip(new_rest.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let added = &new_rest[..new_rest.len() - end];
    let piece = if added.is_empty() {
        &old_rest[..old_rest.len() - end]
    } else {
        added
    };
    match piece {
        " " => tr("Leerzeichen").to_owned(),
        _ => piece.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_change_of_a_text_is_read() {
        assert_eq!(change("Hau", "Haus"), "s");
        assert_eq!(change("Haus", "Hau"), "s");
        assert_eq!(change("aa", "aaa"), "a");
        assert_eq!(change("Müller", "Müler"), "l");
        assert_eq!(change("a b", "a, b"), ",");
        assert_eq!(change("ab", "a b"), "Leerzeichen");
        assert_eq!(change("alt", "neu"), "neu");
        assert_eq!(change("", ""), "");
    }

    #[test]
    fn empty_parts_leave_no_pause() {
        assert_eq!(join(["WLAN", "", "Schalter", "An"]), "WLAN, Schalter, An");
    }
}

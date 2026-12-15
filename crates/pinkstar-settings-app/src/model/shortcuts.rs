// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The compositor's key bindings: its built-in defaults, the `[keys]`
//! overrides of `compositor.toml` and the edits that assign, reset or
//! disable the shortcut of an action.
//!
//! The compositor always loads its defaults and lets the file override
//! them; the value `none` removes a binding. So a default combination is
//! switched off with `none`, while a combination the user added is simply
//! deleted again.

use super::keys;

/// A key combination, compared by meaning rather than spelling.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Combo {
    pub logo: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Canonical key name; `Super` alone stands for tapping Super.
    pub key: String,
}

impl Combo {
    pub fn parse(text: &str) -> Result<Combo, String> {
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let Some((key, mods)) = parts.split_last() else {
            return Err("leere Tastenkombination".into());
        };
        let mut c = Combo {
            logo: false,
            ctrl: false,
            alt: false,
            shift: false,
            key: String::new(),
        };
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "super" | "mod" | "logo" | "win" => c.logo = true,
                "ctrl" | "control" => c.ctrl = true,
                "alt" => c.alt = true,
                "shift" => c.shift = true,
                other => return Err(format!("unbekannte Zusatztaste {other}")),
            }
        }
        if key.is_empty() {
            return Err("Taste fehlt".into());
        }
        c.key = if matches!(
            key.to_ascii_lowercase().as_str(),
            "super" | "mod" | "logo" | "win"
        ) {
            if !mods.is_empty() {
                return Err("Super allein lässt sich nicht kombinieren".into());
            }
            "Super".to_owned()
        } else {
            keys::canonical(key)
        };
        Ok(c)
    }

    /// Tapping Super on its own.
    pub fn is_tap(&self) -> bool {
        self.key == "Super" && !(self.logo || self.ctrl || self.alt || self.shift)
    }

    /// The spelling written to `compositor.toml`.
    pub fn to_config(&self) -> String {
        let mut s = String::new();
        for (on, name) in [
            (self.logo, "Super"),
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
        ] {
            if on {
                s.push_str(name);
                s.push('+');
            }
        }
        s.push_str(&self.key);
        s
    }

    /// The spelling shown to the user.
    pub fn label(&self) -> String {
        if self.is_tap() {
            return "Super (antippen)".to_owned();
        }
        let mut parts: Vec<String> = Vec::new();
        for (on, name) in [
            (self.logo, "Super"),
            (self.ctrl, "Strg"),
            (self.alt, "Alt"),
            (self.shift, "Umschalt"),
        ] {
            if on {
                parts.push(name.to_owned());
            }
        }
        parts.push(keys::label(&self.key));
        parts.join(" + ")
    }
}

/// The compositor's built-in bindings, in its order.
pub fn defaults() -> Vec<(String, String)> {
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

/// German name of an action, the raw text for unknown ones.
pub fn action_label(action: &str) -> String {
    let dir = |d: &str| match d {
        "left" => "links",
        "right" => "rechts",
        "up" => "oben",
        "down" => "unten",
        _ => "",
    };
    let words: Vec<&str> = action.split_whitespace().collect();
    match words.as_slice() {
        ["terminal"] => "Terminal öffnen".into(),
        ["close"] => "Fenster schließen".into(),
        ["fullscreen"] => "Vollbild".into(),
        ["maximize"] => "Maximieren".into(),
        ["minimize"] => "Minimieren".into(),
        ["unminimize"] => "Minimierte zurückholen".into(),
        ["toggle-tiling"] => "Kacheln ein/aus".into(),
        ["toggle-floating"] => "Schwebend ein/aus".into(),
        ["opacity", "up"] => "Deckkraft erhöhen".into(),
        ["opacity", "down"] => "Deckkraft verringern".into(),
        ["emit", "start-menu-toggle"] => "Startmenü".into(),
        ["screenshot"] => "Bildschirmfoto".into(),
        ["focus", d] if !dir(d).is_empty() => format!("Fokus nach {}", dir(d)),
        ["move", d] if !dir(d).is_empty() => format!("Fenster nach {}", dir(d)),
        ["resize", d] if !dir(d).is_empty() => format!("Größe nach {}", dir(d)),
        ["desktop", n] => format!("Arbeitsfläche {n}"),
        ["move-to-desktop", n] => format!("Auf Arbeitsfläche {n}"),
        _ => action.to_owned(),
    }
}

/// The value that removes a binding.
pub const NONE: &str = "none";

/// Bindings in effect: the defaults with the file's entries on top.
/// Entries that do not parse are skipped, as the compositor does.
pub fn effective(file: &[(String, String)]) -> Vec<(Combo, String)> {
    let mut out: Vec<(Combo, String)> = Vec::new();
    for (combo, action) in defaults().iter().chain(file.iter()) {
        let Ok(c) = Combo::parse(combo) else {
            continue;
        };
        out.retain(|(o, _)| *o != c);
        if action.trim() != NONE {
            out.push((c, action.trim().to_owned()));
        }
    }
    out
}

/// One line of the shortcut list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub action: String,
    pub label: String,
    pub combos: Vec<Combo>,
    /// The combos match the defaults.
    pub is_default: bool,
}

impl Row {
    pub fn combo_label(&self) -> String {
        if self.combos.is_empty() {
            "Aus".to_owned()
        } else {
            self.combos
                .iter()
                .map(Combo::label)
                .collect::<Vec<_>>()
                .join(", ")
        }
    }
}

fn default_combos(action: &str) -> Vec<Combo> {
    defaults()
        .into_iter()
        .filter(|(_, a)| a == action)
        .filter_map(|(c, _)| Combo::parse(&c).ok())
        .collect()
}

/// Every action of the defaults in their order, then the actions only the
/// file mentions.
pub fn rows(file: &[(String, String)]) -> Vec<Row> {
    let eff = effective(file);
    let mut actions: Vec<String> = Vec::new();
    let named = defaults().into_iter().map(|(_, a)| a);
    for a in named.chain(eff.iter().map(|(_, a)| a.clone())) {
        if !actions.contains(&a) {
            actions.push(a);
        }
    }
    actions
        .into_iter()
        .map(|action| {
            let combos: Vec<Combo> = eff
                .iter()
                .filter(|(_, a)| *a == action)
                .map(|(c, _)| c.clone())
                .collect();
            let mut want = default_combos(&action);
            let mut have = combos.clone();
            want.sort_by_key(Combo::to_config);
            have.sort_by_key(Combo::to_config);
            Row {
                label: action_label(&action),
                is_default: want == have,
                combos,
                action,
            }
        })
        .collect()
}

/// The action `combo` triggers, unless it is `except`.
pub fn conflict(file: &[(String, String)], combo: &Combo, except: &str) -> Option<String> {
    effective(file)
        .into_iter()
        .find(|(c, a)| c == combo && a != except)
        .map(|(_, a)| a)
}

/// A change of one `[keys]` entry: `Some(value)` writes it, `None` deletes
/// the line so the default applies again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub combo: Combo,
    pub value: Option<String>,
}

fn is_default(combo: &Combo) -> Option<String> {
    defaults()
        .into_iter()
        .find(|(c, _)| Combo::parse(c).is_ok_and(|c| c == *combo))
        .map(|(_, a)| a)
}

/// Take `combo` away from whatever has it now.
fn release(combo: &Combo) -> Edit {
    Edit {
        combo: combo.clone(),
        value: is_default(combo).map(|_| NONE.to_owned()),
    }
}

/// Make `combo` the only shortcut of `action`; other actions lose it.
pub fn assign(file: &[(String, String)], action: &str, combo: &Combo) -> Vec<Edit> {
    let mut edits: Vec<Edit> = effective(file)
        .into_iter()
        .filter(|(c, a)| a == action && c != combo)
        .map(|(c, _)| release(&c))
        .collect();
    let value = if is_default(combo).as_deref() == Some(action) {
        None
    } else {
        Some(action.to_owned())
    };
    edits.push(Edit {
        combo: combo.clone(),
        value,
    });
    edits
}

/// Back to the built-in shortcuts of `action`.
pub fn reset(file: &[(String, String)], action: &str) -> Vec<Edit> {
    let mut edits: Vec<Edit> = effective(file)
        .into_iter()
        .filter(|(c, a)| a == action && is_default(c).as_deref() != Some(action))
        .map(|(c, _)| release(&c))
        .collect();
    for c in default_combos(action) {
        edits.push(Edit {
            combo: c,
            value: None,
        });
    }
    edits
}

/// No shortcut for `action`.
pub fn disable(file: &[(String, String)], action: &str) -> Vec<Edit> {
    effective(file)
        .into_iter()
        .filter(|(_, a)| a == action)
        .map(|(c, _)| release(&c))
        .collect()
}

/// Apply edits to a file's `[keys]` list, matching entries by meaning.
pub fn apply(file: &mut Vec<(String, String)>, edits: &[Edit]) {
    for e in edits {
        let pos = file
            .iter()
            .position(|(c, _)| Combo::parse(c).is_ok_and(|c| c == e.combo));
        match (&e.value, pos) {
            (Some(v), Some(i)) => {
                if let Some(entry) = file.get_mut(i) {
                    entry.1 = v.clone();
                }
            }
            (Some(v), None) => file.push((e.combo.to_config(), v.clone())),
            (None, Some(i)) => {
                file.remove(i);
            }
            (None, None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(s: &str) -> Combo {
        Combo::parse(s).unwrap_or_else(|e| panic!("{e}"))
    }

    fn file(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    fn after(f: &[(String, String)], edits: &[Edit]) -> Vec<(String, String)> {
        let mut f = f.to_vec();
        apply(&mut f, edits);
        f
    }

    fn row<'a>(rows: &'a [Row], action: &str) -> &'a Row {
        rows.iter()
            .find(|r| r.action == action)
            .unwrap_or_else(|| panic!("{action} fehlt"))
    }

    #[test]
    fn combos_compare_by_meaning() {
        assert_eq!(combo("super+SHIFT+Q"), combo("Super+Shift+q"));
        assert_eq!(combo("Super+Enter"), combo("Super+Return"));
        assert_eq!(combo("Shift+Super+f").to_config(), "Super+Shift+f");
        assert!(combo("Super").is_tap());
        assert!(Combo::parse("Ctrl+Super").is_err());
        assert!(Combo::parse("Hyper+a").is_err());
        assert!(Combo::parse("Super+").is_err());
        assert_eq!(combo("Super+Ctrl+Left").label(), "Super + Strg + Links");
    }

    #[test]
    fn defaults_parse_and_cover_every_action() {
        for (c, _) in defaults() {
            assert!(Combo::parse(&c).is_ok(), "{c}");
        }
        let rows = rows(&[]);
        assert!(rows.iter().all(|r| r.is_default && !r.combos.is_empty()));
        assert_eq!(row(&rows, "close").combos.len(), 2);
        assert_eq!(row(&rows, "terminal").label, "Terminal öffnen");
        assert_eq!(row(&rows, "move-to-desktop 3").label, "Auf Arbeitsfläche 3");
    }

    #[test]
    fn file_entries_override_and_none_removes() {
        let f = file(&[
            ("Super+f", "none"),
            ("Super+Shift+f", "fullscreen"),
            ("Super+e", "spawn foot"),
        ]);
        let rows = rows(&f);
        let full = row(&rows, "fullscreen");
        assert_eq!(full.combos, [combo("Super+Shift+f")]);
        assert!(!full.is_default);
        assert_eq!(row(&rows, "spawn foot").combos, [combo("Super+e")]);
    }

    #[test]
    fn conflicts_name_the_other_action() {
        assert_eq!(
            conflict(&[], &combo("Super+f"), "terminal").as_deref(),
            Some("fullscreen")
        );
        assert_eq!(conflict(&[], &combo("Super+f"), "fullscreen"), None);
        assert_eq!(conflict(&[], &combo("Super+y"), "terminal"), None);
    }

    #[test]
    fn assigning_moves_the_shortcut() {
        let f = after(&[], &assign(&[], "fullscreen", &combo("Super+Shift+f")));
        assert_eq!(
            f,
            file(&[("Super+f", "none"), ("Super+Shift+f", "fullscreen")])
        );
        // Taking a combination from another action leaves that one without.
        let f2 = after(&f, &assign(&f, "terminal", &combo("Super+Shift+f")));
        let rows = rows(&f2);
        assert_eq!(row(&rows, "terminal").combos, [combo("Super+Shift+f")]);
        assert!(row(&rows, "fullscreen").combos.is_empty());
        assert_eq!(row(&rows, "fullscreen").combo_label(), "Aus");
    }

    #[test]
    fn assigning_the_default_back_cleans_up() {
        let f = after(&[], &assign(&[], "fullscreen", &combo("Super+Shift+f")));
        let f = after(&f, &assign(&f, "fullscreen", &combo("Super+f")));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn reset_restores_the_defaults() {
        let f = file(&[
            ("Super+q", "none"),
            ("Super+x", "close"),
            ("super+shift+Q", "maximize"),
        ]);
        let f = after(&f, &reset(&f, "close"));
        assert!(f.is_empty(), "{f:?}");
        assert!(rows(&f).iter().all(|r| r.is_default));
    }

    #[test]
    fn disable_switches_defaults_off_and_drops_own_entries() {
        let f = file(&[("Super+x", "close")]);
        let f = after(&f, &disable(&f, "close"));
        assert_eq!(f, file(&[("Super+q", "none"), ("Super+Shift+q", "none")]));
        assert!(row(&rows(&f), "close").combos.is_empty());
    }
}

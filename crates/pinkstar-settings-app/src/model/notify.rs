// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Per-application notification switches in `notifications-apps.toml`.
//!
//! The file only lists muted applications, as `"id" = false` in `[apps]`,
//! so a new application is allowed until the user mutes it.

use std::collections::BTreeSet;

use pinkstar_i18n::tr;

fn header() -> String {
    format!(
        "# {}\n# {}\n",
        tr("Benachrichtigungen je Anwendung, geschrieben von den Einstellungen."),
        tr("false: die Anwendung darf keine Benachrichtigungen zeigen.")
    )
}

/// The muted application IDs; a broken file mutes nothing.
pub fn muted(text: &str) -> BTreeSet<String> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return BTreeSet::new();
    };
    table
        .get("apps")
        .and_then(|v| v.as_table())
        .map(|apps| {
            apps.iter()
                .filter(|(_, v)| v.as_bool() == Some(false))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The file text for a set of muted applications.
pub fn render(muted: &BTreeSet<String>) -> String {
    let mut table = toml::Table::new();
    for id in muted {
        table.insert(id.clone(), toml::Value::Boolean(false));
    }
    let mut root = toml::Table::new();
    root.insert("apps".into(), toml::Value::Table(table));
    format!("{}\n{root}", header())
}

/// The text after switching one application.
pub fn set(text: &str, id: &str, allowed: bool) -> String {
    let mut set = muted(text);
    if allowed {
        set.remove(id);
    } else {
        set.insert(id.to_owned());
    }
    render(&set)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let text = set("", "org.example.Mail.desktop", false);
        assert!(text.starts_with('#'));
        assert!(muted(&text).contains("org.example.Mail.desktop"));
        let text = set(&text, "foot.desktop", false);
        assert_eq!(muted(&text).len(), 2);
        let text = set(&text, "org.example.Mail.desktop", true);
        assert_eq!(
            muted(&text).into_iter().collect::<Vec<_>>(),
            vec!["foot.desktop".to_string()]
        );
    }

    #[test]
    fn true_values_and_garbage_mute_nothing() {
        assert!(muted("[apps]\n\"a\" = true\n").is_empty());
        assert!(muted("this is not toml [").is_empty());
        assert!(muted("apps = 3").is_empty());
    }
}

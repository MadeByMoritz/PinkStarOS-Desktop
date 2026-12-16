// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Every text the user can see, in one place.
//!
//! The desktop will get a central language switch; until then the texts
//! are German. Code elsewhere only refers to [`texts`], so a second
//! language is one more [`Texts`] value and a different return here.

/// The texts of the user interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Texts {
    pub app_name: &'static str,
    pub menu_copy: &'static str,
    pub menu_paste: &'static str,
    pub menu_select_all: &'static str,
    pub menu_open_link: &'static str,
    pub menu_copy_link: &'static str,
    pub menu_find: &'static str,
    pub menu_new_tab: &'static str,
    pub menu_close_tab: &'static str,
    pub menu_settings: &'static str,
    pub key_ctrl_shift: &'static str,
    pub search_placeholder: &'static str,
    pub search_previous: &'static str,
    pub search_next: &'static str,
    pub search_case: &'static str,
    pub search_close: &'static str,
    pub search_none: &'static str,
    pub close_title: &'static str,
    pub close_tab_text: &'static str,
    pub close_window_text: &'static str,
    pub close_confirm: &'static str,
    pub close_cancel: &'static str,
    pub exited_code: &'static str,
    pub exited_signal: &'static str,
    pub exited_hint: &'static str,
    pub spawn_failed: &'static str,
    pub settings_title: &'static str,
    pub settings_font: &'static str,
    pub settings_font_size: &'static str,
    pub settings_scrollback: &'static str,
    pub settings_cursor: &'static str,
    pub settings_cursor_block: &'static str,
    pub settings_cursor_underline: &'static str,
    pub settings_cursor_bar: &'static str,
    pub settings_cursor_blink: &'static str,
    pub settings_bell: &'static str,
    pub settings_opacity: &'static str,
    pub settings_prompt: &'static str,
    pub prompt_pinkstar: &'static str,
    pub prompt_classic: &'static str,
    pub prompt_system: &'static str,
    pub prompt_title: &'static str,
    pub prompt_text: &'static str,
    pub settings_file_hint: &'static str,
    pub settings_ok: &'static str,
    pub settings_cancel: &'static str,
    pub settings_save_failed: &'static str,
    pub usage: &'static str,
    pub unknown_option: &'static str,
    pub missing_value: &'static str,
    pub config_broken: &'static str,
}

const DE: Texts = Texts {
    app_name: "Komet",
    menu_copy: "Kopieren",
    menu_paste: "Einfügen",
    menu_select_all: "Alles auswählen",
    menu_open_link: "Link öffnen",
    menu_copy_link: "Link kopieren",
    menu_find: "Suchen ...",
    menu_new_tab: "Neuer Tab",
    menu_close_tab: "Tab schließen",
    menu_settings: "Einstellungen ...",
    key_ctrl_shift: "Strg+Umschalt+",
    search_placeholder: "Suchen",
    search_previous: "Vorheriger Treffer",
    search_next: "Nächster Treffer",
    search_case: "Groß-/Kleinschreibung beachten",
    search_close: "Suche schließen",
    search_none: "Kein Treffer",
    close_title: "Programm läuft noch",
    close_tab_text: "In diesem Tab läuft noch „{}“. Beim Schließen wird es beendet.",
    close_window_text:
        "In diesem Fenster laufen noch Programme ({}). Beim Schließen werden sie beendet.",
    close_confirm: "Schließen",
    close_cancel: "Abbrechen",
    exited_code: "[Programm beendet mit Code {}]",
    exited_signal: "[Programm beendet durch Signal {}]",
    exited_hint: "Eingabetaste schließt den Tab.",
    spawn_failed: "Das Programm konnte nicht gestartet werden: {}",
    settings_title: "Einstellungen",
    settings_font: "Schrift",
    settings_font_size: "Größe",
    settings_scrollback: "Zeilen im Verlauf",
    settings_cursor: "Cursor",
    settings_cursor_block: "Block",
    settings_cursor_underline: "Unterstrich",
    settings_cursor_bar: "Balken",
    settings_cursor_blink: "Cursor blinkt",
    settings_bell: "Glocke sichtbar anzeigen",
    settings_opacity: "Deckkraft des Hintergrunds",
    settings_prompt: "Prompt neuer Tabs",
    prompt_pinkstar: "PinkStarOS",
    prompt_classic: "Klassisch",
    prompt_system: "System",
    prompt_title: "Welchen Prompt soll die Shell zeigen?",
    prompt_text: "PinkStarOS: benutzer:~$ in den Farben des Desktops. \
                  Klassisch: benutzer@rechner:~$. \
                  System: Komet ändert nichts, es gilt der Prompt der Distribution. \
                  Die Wahl lässt sich später in den Einstellungen ändern; \
                  die eigenen Startdateien der Shell bleiben unberührt.",
    settings_file_hint: "Farben und weitere Werte stehen in {}.",
    settings_ok: "OK",
    settings_cancel: "Abbrechen",
    settings_save_failed: "Die Einstellungen konnten nicht gespeichert werden: {}",
    usage: "Aufruf: komet [OPTIONEN] [-e BEFEHL [ARGUMENTE ...]]\n\n\
            Optionen:\n  \
            -e BEFEHL ...               Befehl statt der Login-Shell starten\n  \
            --working-directory PFAD    Arbeitsverzeichnis des ersten Tabs\n  \
            --title TITEL               fester Fenstertitel\n  \
            -h, --help                  diese Hilfe\n  \
            -V, --version               Version",
    unknown_option: "Unbekannte Option: {}",
    missing_value: "Der Option {} fehlt ein Wert.",
    config_broken: "{} ist fehlerhaft, es gelten die Standardwerte: {}",
};

/// The texts of the current language.
pub fn texts() -> &'static Texts {
    &DE
}

/// Replaces the first `{}` of a text with `value`.
pub fn fill(template: &str, value: &str) -> String {
    template.replacen("{}", value, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_the_placeholder_once() {
        assert_eq!(fill("a {} b {}", "x"), "a x b {}");
        assert_eq!(fill("ohne", "x"), "ohne");
    }

    #[test]
    fn templates_have_their_placeholder() {
        let t = texts();
        for s in [
            t.close_tab_text,
            t.close_window_text,
            t.exited_code,
            t.exited_signal,
            t.spawn_failed,
            t.settings_file_hint,
            t.settings_save_failed,
            t.unknown_option,
            t.missing_value,
            t.config_broken,
        ] {
            assert!(s.contains("{}"), "{s}");
        }
    }
}

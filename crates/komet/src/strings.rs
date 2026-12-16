// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Every text the user can see, in one place.
//!
//! The German text is the key of the translation in `i18n/en.toml`. Code
//! elsewhere only refers to [`texts`].

use pinkstar_i18n::tr;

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

/// The texts in the language set at the moment.
pub fn texts() -> Texts {
    Texts {
        app_name: tr("Komet"),
        menu_copy: tr("Kopieren"),
        menu_paste: tr("Einfügen"),
        menu_select_all: tr("Alles auswählen"),
        menu_open_link: tr("Link öffnen"),
        menu_copy_link: tr("Link kopieren"),
        menu_find: tr("Suchen ..."),
        menu_new_tab: tr("Neuer Tab"),
        menu_close_tab: tr("Tab schließen"),
        menu_settings: tr("Einstellungen ..."),
        key_ctrl_shift: tr("Strg+Umschalt+"),
        search_placeholder: tr("Suchen"),
        search_previous: tr("Vorheriger Treffer"),
        search_next: tr("Nächster Treffer"),
        search_case: tr("Groß-/Kleinschreibung beachten"),
        search_close: tr("Suche schließen"),
        search_none: tr("Kein Treffer"),
        close_title: tr("Programm läuft noch"),
        close_tab_text: tr("In diesem Tab läuft noch „{}“. Beim Schließen wird es beendet."),
        close_window_text: tr(
            "In diesem Fenster laufen noch Programme ({}). Beim Schließen werden sie beendet.",
        ),
        close_confirm: tr("Schließen"),
        close_cancel: tr("Abbrechen"),
        exited_code: tr("[Programm beendet mit Code {}]"),
        exited_signal: tr("[Programm beendet durch Signal {}]"),
        exited_hint: tr("Eingabetaste schließt den Tab."),
        spawn_failed: tr("Das Programm konnte nicht gestartet werden: {}"),
        settings_title: tr("Einstellungen"),
        settings_font: tr("Schrift"),
        settings_font_size: tr("Größe"),
        settings_scrollback: tr("Zeilen im Verlauf"),
        settings_cursor: tr("Cursor"),
        settings_cursor_block: tr("Block"),
        settings_cursor_underline: tr("Unterstrich"),
        settings_cursor_bar: tr("Balken"),
        settings_cursor_blink: tr("Cursor blinkt"),
        settings_bell: tr("Glocke sichtbar anzeigen"),
        settings_opacity: tr("Deckkraft des Hintergrunds"),
        settings_prompt: tr("Prompt neuer Tabs"),
        prompt_pinkstar: tr("PinkStarOS"),
        prompt_classic: tr("Klassisch"),
        prompt_title: tr("Welchen Prompt soll die Shell zeigen?"),
        prompt_text: tr("PinkStarOS: benutzer:~$ in den Farben des Desktops. \
                  Klassisch: benutzer@rechner:~$ wie in Debian üblich. \
                  Die Wahl lässt sich später in den Einstellungen ändern; \
                  die eigenen Startdateien der Shell bleiben unberührt."),
        settings_file_hint: tr("Farben und weitere Werte stehen in {}."),
        settings_ok: tr("OK"),
        settings_cancel: tr("Abbrechen"),
        settings_save_failed: tr("Die Einstellungen konnten nicht gespeichert werden: {}"),
        usage: tr("Aufruf: komet [OPTIONEN] [-e BEFEHL [ARGUMENTE ...]]\n\n\
            Optionen:\n  \
            -e BEFEHL ...               Befehl statt der Login-Shell starten\n  \
            --working-directory PFAD    Arbeitsverzeichnis des ersten Tabs\n  \
            --title TITEL               fester Fenstertitel\n  \
            -h, --help                  diese Hilfe\n  \
            -V, --version               Version"),
        unknown_option: tr("Unbekannte Option: {}"),
        missing_value: tr("Der Option {} fehlt ein Wert."),
        config_broken: tr("{} ist fehlerhaft, es gelten die Standardwerte: {}"),
    }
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

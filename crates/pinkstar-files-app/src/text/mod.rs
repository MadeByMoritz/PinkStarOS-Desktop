// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Every text the program shows, in one place.
//!
//! The desktop will get one switch between German and English; until
//! then the texts are German. Nothing outside this module and its
//! children [`errors`] and [`format`] spells out a visible word, so the
//! switch only has to reach here.

pub mod errors;
pub mod format;

use std::fmt::Display;

// --- Program ---

pub const APP_NAME: &str = "Dateimanager";
pub const ABOUT_TITLE: &str = "Über den Dateimanager";
pub const ABOUT_TEXT: &str = "Der Dateimanager von PinkStarOS.";

// --- Buttons shared by the dialogs ---

pub const OK: &str = "OK";
pub const CANCEL: &str = "Abbrechen";
pub const CLOSE: &str = "&Schließen";

// --- Places and kinds ---

pub const TRASH: &str = "Papierkorb";
pub const HOME: &str = "Persönlicher Ordner";
pub const FILESYSTEM: &str = "Dateisystem";
pub const FOLDER: &str = "Ordner";
pub const BROKEN_LINK: &str = "Defekte Verknüpfung";
pub const UNKNOWN_KIND: &str = "Unbekannt";
pub const UNKNOWN_DATE: &str = "unbekannt";
pub const SECTION_PLACES: &str = "Orte";
pub const SECTION_BOOKMARKS: &str = "Lesezeichen";
pub const SECTION_DRIVES: &str = "Geräte";
pub const MOCK_STICK: &str = "USB-Stick";
pub const MOCK_CARD: &str = "Speicherkarte";
pub const MOCK_FOLDER: &str = "Fotos";
pub const MOCK_README: &str = "Liesmich.txt";
pub const MOCK_README_TEXT: &str = "Ein erfundener USB-Stick.\\n";

// --- Names of file operations, for the progress window and the undo entries ---

pub const OP_COPY: &str = "Kopieren";
pub const OP_MOVE: &str = "Verschieben";
pub const OP_TRASH: &str = "In den Papierkorb verschieben";
pub const OP_DELETE: &str = "Endgültig löschen";
pub const OP_RESTORE: &str = "Wiederherstellen";
pub const OP_EMPTY_TRASH: &str = "Papierkorb leeren";
pub const OP_UNDO: &str = "Rückgängig";
pub const OP_REDO: &str = "Wiederholen";
pub const OP_RENAME: &str = "Umbenennen";
pub const OP_CREATE: &str = "Neu erstellen";

// --- Checks of a new name ---

pub const NAME_EMPTY: &str = "Der Name darf nicht leer sein.";
pub const NAME_SLASH: &str = "Der Name darf keinen Schrägstrich „/“ enthalten.";
pub const NAME_NUL: &str = "Der Name darf kein Nullzeichen enthalten.";
pub const NAME_DOTS: &str = "„.“ und „..“ sind keine erlaubten Namen.";
pub const NAME_TOO_LONG: &str = "Der Name ist zu lang.";
pub const NAME_HIDDEN: &str = "Namen mit Punkt am Anfang sind versteckt.";
pub const NAME_SPACES: &str = "Der Name beginnt oder endet mit Leerzeichen.";
pub const NAME_TAKEN: &str = "Dieser Name ist bereits vergeben.";
pub const NEW_FOLDER_NAME: &str = "Neuer Ordner";
pub const NEW_FILE_NAME: &str = "Neue Datei";

// --- Toolbar, address bar and search bar ---

pub const ADDRESS_HINT: &str = "Ordner oder Adresse";
pub const TIP_BACK: &str = "Zurück (Alt+Links)";
pub const TIP_FORWARD: &str = "Vor (Alt+Rechts)";
pub const TIP_UP: &str = "Übergeordneter Ordner (Alt+Hoch)";
pub const TIP_RELOAD: &str = "Neu laden (F5)";
pub const TIP_DETAILS: &str = "Details (Strg+1)";
pub const TIP_ICONS: &str = "Symbole (Strg+2)";
pub const TIP_NEW_FOLDER: &str = "Neuer Ordner (Strg+Umschalt+N)";
pub const TIP_SEARCH: &str = "Suchen (Strg+F)";
pub const TIP_CLOSE_SEARCH: &str = "Suche schließen (Esc)";
pub const SEARCH_LABEL: &str = "Suchen nach:";
pub const SEARCH_HINT: &str = "Name oder Muster wie *.pdf";

// --- Columns and messages of the folder view ---

pub const COL_NAME: &str = "Name";
pub const COL_SIZE: &str = "Größe";
pub const COL_TYPE: &str = "Typ";
pub const COL_MODIFIED: &str = "Geändert";
pub const COL_PLACE: &str = "Ort";
pub const COL_ORIGIN: &str = "Ursprünglicher Ort";
pub const COL_DELETED: &str = "Gelöscht";
pub const LOADING: &str = "Wird geladen …";
pub const NOTHING_FOUND: &str = "Nichts gefunden.";
pub const TRASH_EMPTY: &str = "Der Papierkorb ist leer.";
pub const FOLDER_EMPTY: &str = "Dieser Ordner ist leer.";
pub const SEARCHING: &str = "Suche läuft …";

// --- Messages when something fails ---

pub const ERR_OPEN: &str = "Das Öffnen ging nicht.";
pub const ERR_OPEN_SOME: &str = "Nicht alles ließ sich öffnen.";
pub const ERR_TERMINAL: &str = "Das Terminal ließ sich nicht öffnen.";
pub const ERR_NO_TERMINAL: &str = "Es ist kein Terminal installiert.";
pub const ERR_APP_GONE: &str = "Die Anwendung ist nicht mehr installiert.";
pub const ERR_NO_PLACE: &str = "Diesen Ort gibt es nicht.";
pub const ERR_ADDRESS: &str = "Diese Adresse lässt sich nicht öffnen.";
pub const ERR_ADDRESS_HINT: &str = "Nur Ordner auf diesem Rechner und der Papierkorb gehen.";
pub const ERR_NEW_FOLDER: &str = "Der Ordner ließ sich nicht anlegen.";
pub const ERR_NEW_FILE: &str = "Die Datei ließ sich nicht anlegen.";
pub const ERR_RENAME: &str = "Umbenennen ging nicht.";
pub const ERR_ASSOCIATION: &str = "Die Zuordnung ließ sich nicht speichern.";
pub const ERR_JOB_START: &str = "Der Auftrag ließ sich nicht starten.";
pub const ERR_FOLDER_GONE: &str = "Der Ordner ist nicht da.";
pub const ERR_BOOKMARKS: &str = "Die Lesezeichen ließen sich nicht speichern.";
pub const ERR_MOUNT: &str = "Das Laufwerk ließ sich nicht einhängen.";
pub const ERR_EJECT: &str = "Das Laufwerk ließ sich nicht auswerfen.";
pub const ERR_UNMOUNT: &str = "Das Laufwerk ließ sich nicht aushängen.";
pub const ERR_PROPS: &str = "Nicht alles ließ sich ändern.";

// --- Questions and the windows of file operations ---

pub const DELETE_HINT: &str = "Gelöschtes lässt sich nicht wiederherstellen.";
pub const DELETE_BUTTON: &str = "&Löschen";
pub const EMPTY_TRASH_QUESTION: &str = "Den Papierkorb leeren?";
pub const EMPTY_TRASH_HINT: &str = "Alles darin wird endgültig gelöscht.";
pub const EMPTY_TRASH_BUTTON: &str = "&Leeren";
pub const BOOKMARK_RENAME_TITLE: &str = "Lesezeichen umbenennen";
pub const BOOKMARK_NAME_LABEL: &str = "Name des Lesezeichens:";
pub const RENAME_BUTTON: &str = "&Umbenennen";
pub const OPEN_WITH_TITLE: &str = "Öffnen mit";
pub const OPEN_BUTTON: &str = "Ö&ffnen";
pub const CHOOSER_COLUMN: &str = "Anwendung";
pub const JOBS_TITLE: &str = "Dateivorgänge";
pub const JOB_FALLBACK: &str = "Dateivorgang";
pub const JOB_PREPARING: &str = "Vorbereiten …";
pub const CONFLICT_TITLE: &str = "Konflikt";
pub const CONFLICT_MERGE_HINT: &str = "Beim Zusammenführen kommt der Inhalt beider Ordner zusammen; bei gleichen Namen wird erneut gefragt.";
pub const CONFLICT_REPLACE_HINT: &str = "Beim Ersetzen wird die vorhandene Datei überschrieben.";
pub const CONFLICT_EXISTING: &str = "Vorhanden";
pub const CONFLICT_INCOMING: &str = "Ersetzen durch";
pub const CONFLICT_FOR_ALL: &str = "Für &alle weiteren Konflikte übernehmen";
pub const CONFLICT_MERGE: &str = "&Zusammenführen";
pub const CONFLICT_REPLACE: &str = "&Ersetzen";
pub const CONFLICT_SKIP: &str = "Ü&berspringen";
pub const CONFLICT_KEEP_BOTH: &str = "&Beide behalten";
pub const ERROR_TITLE: &str = "Fehler";
pub const ERROR_RETRY: &str = "&Wiederholen";
pub const ERROR_SKIP_ALL: &str = "&Alle überspringen";

// --- Properties ---

pub const PROPS_TAB_GENERAL: &str = "&Allgemein";
pub const PROPS_TAB_PERMISSIONS: &str = "&Berechtigungen";
pub const PROPS_TAB_OPEN_WITH: &str = "Ö&ffnen mit";
pub const PROPS_CONTENT: &str = "Inhalt";
pub const PROPS_SIZE_PENDING: &str = "wird berechnet …";
pub const PROPS_COUNT_PENDING: &str = "wird gezählt …";
pub const PROPS_MIXED_TYPES: &str = "Verschiedene Typen";
pub const PROPS_CREATED: &str = "Erstellt";
pub const PROPS_ACCESSED: &str = "Zugriff";
pub const PROPS_OWNER: &str = "Besitzer";
pub const PROPS_GROUP: &str = "Gruppe";
pub const PROPS_OWNER_MAY: &str = "Besitzer darf";
pub const PROPS_GROUP_MAY: &str = "Gruppe darf";
pub const PROPS_OTHERS_MAY: &str = "Andere dürfen";
pub const PROPS_EXECUTABLE: &str = "Als &Programm ausführen erlauben";
pub const PROPS_RECURSIVE: &str = "Auch auf den &Inhalt der Ordner anwenden";
pub const PROPS_NO_APP: &str = "Für diesen Typ ist keine Anwendung bekannt.";
pub const PROPS_FOLDER_APP: &str = "Ordner und gemischte Auswahl öffnen im Dateimanager.";
pub const ONE_FILE: &str = "1 Datei";
pub const ONE_FOLDER: &str = "1 Ordner";
pub const ACCESS_NONE: &str = "Kein Zugriff";
pub const ACCESS_READ: &str = "Nur lesen";
pub const ACCESS_READ_WRITE: &str = "Lesen und schreiben";
pub const ACCESS_DIR_READ: &str = "Inhalt ansehen";
pub const ACCESS_DIR_WRITE: &str = "Inhalt ansehen und ändern";

// --- The list of keyboard shortcuts in the help ---

pub const SHORTCUTS_TITLE: &str = "Tastenkürzel";
pub const HELP_KEYS_TABS: &str = "Strg+T, Strg+W";
pub const HELP_TABS: &str = "Tab öffnen, schließen";
pub const HELP_KEYS_NEXT_TAB: &str = "Strg+Tab";
pub const HELP_NEXT_TAB: &str = "Nächster Tab";
pub const HELP_KEYS_HISTORY: &str = "Alt+Links, Alt+Rechts";
pub const HELP_HISTORY: &str = "Zurück, vor";
pub const HELP_KEYS_UP: &str = "Alt+Hoch, Rücktaste";
pub const HELP_RENAME: &str = "Umbenennen";
pub const HELP_NEW_FOLDER: &str = "Neuer Ordner";
pub const HELP_UP: &str = "Übergeordneter Ordner";
pub const HELP_LOCATION: &str = "Ort eingeben";
pub const HELP_SEARCH: &str = "Suchen";
pub const HELP_RELOAD: &str = "Neu laden";
pub const HELP_KEYS_PANES: &str = "F6, Umschalt+F6";
pub const HELP_PANES: &str = "Nächster, voriger Bereich";
pub const HELP_KEYS_CLIPBOARD: &str = "Strg+C, Strg+X, Strg+V";
pub const HELP_CLIPBOARD: &str = "Kopieren, ausschneiden, einfügen";
pub const HELP_KEYS_UNDO: &str = "Strg+Z, Strg+Umschalt+Z";
pub const HELP_UNDO: &str = "Rückgängig, wiederholen";
pub const HELP_KEYS_DELETE: &str = "Entf, Umschalt+Entf";
pub const HELP_DELETE: &str = "Papierkorb, endgültig löschen";
pub const HELP_HIDDEN: &str = "Versteckte Dateien";
pub const HELP_KEYS_VIEW: &str = "Strg+1, Strg+2, Strg+Plus";
pub const HELP_VIEW: &str = "Details, Symbole, größer";
pub const HELP_KEYS_PROPS: &str = "Alt+Eingabe, Menütaste";
pub const HELP_PROPS: &str = "Eigenschaften, Kontextmenü";

// --- Keys as the menus show them ---

pub const KEY_CTRL_N: &str = "Strg+N";
pub const KEY_CTRL_T: &str = "Strg+T";
pub const KEY_CTRL_W: &str = "Strg+W";
pub const KEY_CTRL_Q: &str = "Strg+Q";
pub const KEY_CTRL_Z: &str = "Strg+Z";
pub const KEY_CTRL_SHIFT_Z: &str = "Strg+Umschalt+Z";
pub const KEY_CTRL_X: &str = "Strg+X";
pub const KEY_CTRL_C: &str = "Strg+C";
pub const KEY_CTRL_V: &str = "Strg+V";
pub const KEY_CTRL_A: &str = "Strg+A";
pub const KEY_CTRL_SHIFT_I: &str = "Strg+Umschalt+I";
pub const KEY_CTRL_F: &str = "Strg+F";
pub const KEY_CTRL_L: &str = "Strg+L";
pub const KEY_CTRL_H: &str = "Strg+H";
pub const KEY_CTRL_D: &str = "Strg+D";
pub const KEY_CTRL_1: &str = "Strg+1";
pub const KEY_CTRL_2: &str = "Strg+2";
pub const KEY_CTRL_0: &str = "Strg+0";
pub const KEY_CTRL_PLUS: &str = "Strg++";
pub const KEY_CTRL_MINUS: &str = "Strg+-";
pub const KEY_CTRL_SHIFT_N: &str = "Strg+Umschalt+N";
pub const KEY_ALT_ENTER: &str = "Alt+Eingabe";
pub const KEY_ALT_LEFT: &str = "Alt+Links";
pub const KEY_ALT_RIGHT: &str = "Alt+Rechts";
pub const KEY_ALT_UP: &str = "Alt+Hoch";
pub const KEY_ALT_HOME: &str = "Alt+Pos1";
pub const KEY_DELETE: &str = "Entf";
pub const KEY_SHIFT_DELETE: &str = "Umschalt+Entf";

// --- Menus; `&` marks the mnemonic ---

pub const MENU_FILE: &str = "&Datei";
pub const MENU_EDIT: &str = "&Bearbeiten";
pub const MENU_VIEW: &str = "&Ansicht";
pub const MENU_GO: &str = "&Gehe zu";
pub const MENU_HELP: &str = "&Hilfe";
pub const M_NEW_WINDOW: &str = "Neues &Fenster";
pub const M_NEW_TAB: &str = "Neuer &Tab";
pub const M_NEW_FOLDER: &str = "Neuer &Ordner …";
pub const M_NEW_FILE: &str = "Neue leere &Datei …";
pub const M_OPEN: &str = "Ö&ffnen";
pub const M_OPEN_TERMINAL: &str = "Im &Terminal öffnen";
pub const M_PROPERTIES: &str = "&Eigenschaften";
pub const M_CLOSE_TAB: &str = "Tab &schließen";
pub const M_QUIT: &str = "&Beenden";
pub const M_UNDO: &str = "&Rückgängig";
pub const M_REDO: &str = "&Wiederholen";
pub const M_CUT: &str = "&Ausschneiden";
pub const M_COPY: &str = "&Kopieren";
pub const M_PASTE: &str = "&Einfügen";
pub const M_RENAME: &str = "&Umbenennen …";
pub const M_TRASH: &str = "In den &Papierkorb";
pub const M_DELETE: &str = "Endgültig &löschen …";
pub const M_SELECT_ALL: &str = "&Alles auswählen";
pub const M_INVERT: &str = "Auswahl u&mkehren";
pub const M_SEARCH: &str = "&Suchen …";
pub const M_DETAILS: &str = "&Details";
pub const M_ICONS: &str = "&Symbole";
pub const M_SORT: &str = "&Sortieren nach";
pub const M_SORT_NAME: &str = "&Name";
pub const M_SORT_SIZE: &str = "&Größe";
pub const M_SORT_TYPE: &str = "&Typ";
pub const M_SORT_MODIFIED: &str = "Ä&nderungsdatum";
pub const M_SORT_DESCENDING: &str = "&Absteigend";
pub const M_SORT_DIRS_FIRST: &str = "&Ordner zuerst";
pub const M_HIDDEN: &str = "&Versteckte Dateien";
pub const M_ZOOM_IN: &str = "Ver&größern";
pub const M_ZOOM_OUT: &str = "Ver&kleinern";
pub const M_ZOOM_RESET: &str = "&Normalgröße";
pub const M_RELOAD: &str = "&Neu laden";
pub const M_BACK: &str = "&Zurück";
pub const M_FORWARD: &str = "&Vor";
pub const M_UP: &str = "Ü&bergeordneter Ordner";
pub const M_HOME: &str = "&Persönlicher Ordner";
pub const M_GO_TRASH: &str = "Papier&korb";
pub const M_LOCATION: &str = "&Ort eingeben …";
pub const M_BOOKMARK_ADD: &str = "&Lesezeichen hinzufügen";
pub const M_BOOKMARK_REMOVE: &str = "&Lesezeichen entfernen";
pub const M_SHORTCUTS: &str = "&Tastenkürzel";
pub const M_ABOUT: &str = "Ü&ber den Dateimanager";
pub const M_RESTORE: &str = "&Wiederherstellen";
pub const M_EMPTY_TRASH: &str = "Papierkorb &leeren …";
pub const M_OTHER_APP: &str = "&Andere Anwendung …";
pub const M_OPEN_WITH: &str = "Öffnen &mit";
pub const M_OPEN_IN_TAB: &str = "In neuem &Tab öffnen";
pub const M_PASTE_INTO: &str = "In den Ordner &einfügen";
pub const M_REMOVE: &str = "&Entfernen";
pub const M_UNMOUNT: &str = "&Aushängen";
pub const M_MOUNT: &str = "&Einhängen";
pub const M_EJECT: &str = "Aus&werfen";
pub const M_CLOSE_OTHER_TABS: &str = "&Andere Tabs schließen";

// --- Command line ---

pub const CLI_USAGE: &str = "\
Aufruf: pinkstar-files [OPTIONEN] [ORT …]

Öffnet jeden ORT (Ordner, Datei, file://- oder trash:///-Adresse) in einem
eigenen Tab. Bei einer Datei wird ihr Ordner geöffnet und sie ausgewählt.

Optionen:
  --select DATEI     Ordner von DATEI öffnen und DATEI auswählen
  --stats            Startzeit, Ladezeit und Speicher ausgeben
  --quit-after MS    nach MS Millisekunden beenden (für Messungen)
  --mock-drives      erfundene Laufwerke zeigen (für Bildschirmfotos)
  -h, --help         diese Hilfe zeigen
";
pub const CLI_SELECT_NEEDS_FILE: &str = "--select braucht eine Datei";
pub const CLI_QUIT_NEEDS_MS: &str = "--quit-after braucht Millisekunden";

pub fn cli_not_local(input: impl Display) -> String {
    format!("„{input}“ ist keine lokale Adresse")
}

pub fn cli_missing(input: impl Display) -> String {
    format!("„{input}“ gibt es nicht")
}

pub fn cli_bad_duration(value: impl Display) -> String {
    format!("ungültige Dauer: {value}")
}

pub fn cli_unknown_option(option: impl Display) -> String {
    format!("unbekannte Option {option}")
}

/// Lines of `--stats`.
pub fn stats_first_frame(frame_ms: f64, process_ms: f64) -> String {
    format!("erstes Bild nach {frame_ms:.1} ms (Prozessstart {process_ms:.1} ms)")
}

pub fn stats_first_rows(entries: usize, ms: f64) -> String {
    format!("erste {entries} Einträge nach {ms:.1} ms")
}

pub fn stats_loaded(entries: usize, ms: f64) -> String {
    format!("geladen: {entries} Einträge nach {ms:.1} ms")
}

pub fn stats_summary(entries: usize, mib: f64, frames: impl Display) -> String {
    format!("Einträge {entries}, Speicher {mib:.1} MiB, Bilder {frames}")
}

// --- Texts with parts filled in ---

/// Title of a main window showing `place`.
pub fn window_title(place: impl Display) -> String {
    format!("{place} – {APP_NAME}")
}

pub fn search_title(query: impl Display, place: impl Display) -> String {
    format!("Suche nach „{query}“ – {place}")
}

pub fn hits(n: usize) -> String {
    format!("{n} Treffer")
}

/// Hits while the search still runs.
pub fn hits_so_far(n: usize) -> String {
    format!("{n} Treffer …")
}

pub fn free_space(size: impl Display) -> String {
    format!("Freier Speicher: {size}")
}

pub fn folder_unreadable(reason: impl Display) -> String {
    format!("Der Ordner lässt sich nicht öffnen: {reason}")
}

pub fn not_found(path: impl Display) -> String {
    format!("„{path}“ wurde nicht gefunden.")
}

pub fn gone(path: impl Display) -> String {
    format!("„{path}“ gibt es nicht mehr.")
}

pub fn exists_here(name: impl Display) -> String {
    format!("„{name}“ gibt es hier schon.")
}

pub fn exists_again(name: impl Display) -> String {
    format!("„{name}“ gibt es inzwischen wieder.")
}

pub fn exists_again_at_origin(name: impl Display) -> String {
    format!("„{name}“ gibt es am alten Ort schon wieder.")
}

/// Menu entry "undo: move".
pub fn undo_of(what: impl Display) -> String {
    format!("&Rückgängig: {what}")
}

pub fn redo_of(what: impl Display) -> String {
    format!("&Wiederholen: {what}")
}

pub fn open_with_app(app: impl Display) -> String {
    format!("Ö&ffnen mit {app}")
}

pub fn open_with_question(name: impl Display) -> String {
    format!("Womit soll „{name}“ geöffnet werden?")
}

pub fn open_many_with_question(n: usize) -> String {
    format!("Womit sollen {} geöffnet werden?", format::objects(n))
}

pub fn always_use_for(kind: impl Display) -> String {
    format!("Immer für „{kind}“ verwenden")
}

pub fn open_type_with(kind: impl Display) -> String {
    format!("Dateien vom Typ „{kind}“ öffnen mit:")
}

pub fn delete_question(name: impl Display) -> String {
    format!("„{name}“ endgültig löschen?")
}

pub fn delete_many_question(n: usize) -> String {
    format!("{} endgültig löschen?", format::objects(n))
}

pub fn conflict_folder(name: impl Display) -> String {
    format!("Den Ordner „{name}“ gibt es hier schon.")
}

pub fn conflict_file(name: impl Display) -> String {
    format!("Die Datei „{name}“ gibt es hier schon.")
}

pub fn modified_on(date: impl Display) -> String {
    format!("Geändert: {date}")
}

/// Heading when `job` stumbled over the entry `name`.
pub fn job_failed_on(job: impl Display, name: impl Display) -> String {
    format!("{job}: „{name}“ ging nicht.")
}

pub fn job_incomplete(job: impl Display) -> String {
    format!("{job}: nicht alles ging.")
}

/// Closes a list of errors that was cut short.
pub fn and_more(n: usize) -> String {
    format!("\n… und {n} weitere")
}

/// Progress while a job still counts what it has to do.
pub fn counted(n: usize) -> String {
    format!("{} gezählt", format::objects(n))
}

/// "3 MB von 40 MB".
pub fn of(done: impl Display, total: impl Display) -> String {
    format!("{done} von {total}")
}

pub fn per_second(size: impl Display) -> String {
    format!(" · {size}/s")
}

pub fn files(n: impl Display) -> String {
    format!("{n} Dateien")
}

pub fn folders(n: impl Display) -> String {
    format!("{n} Ordner")
}

pub fn unreadable(n: impl Display) -> String {
    format!(" ({n} nicht lesbar)")
}

pub fn properties_of(name: impl Display) -> String {
    format!("Eigenschaften von „{name}“")
}

pub fn properties_of_many(n: usize) -> String {
    format!("Eigenschaften von {}", format::objects(n))
}

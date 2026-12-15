// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! German texts for the errors of the libraries below, whose own messages
//! are English and meant for logs.

use std::io;

use pinkstar_files::drives::DrivesError;
use pinkstar_files::trash::TrashError;
use pinkstar_xdg::LaunchError;

/// The usual reasons by error kind; the raw OS text follows for the rest.
pub fn io_text(e: &io::Error) -> String {
    use io::ErrorKind as K;
    let text = match e.kind() {
        K::NotFound => "Die Datei oder der Ordner existiert nicht (mehr).",
        K::PermissionDenied => "Zugriff verweigert.",
        K::AlreadyExists => "Es gibt bereits eine Datei mit diesem Namen.",
        K::StorageFull => "Auf dem Datenträger ist kein Platz mehr frei.",
        K::QuotaExceeded => "Das Speicherkontingent ist erschöpft.",
        K::ReadOnlyFilesystem => "Der Datenträger ist schreibgeschützt.",
        K::DirectoryNotEmpty => "Der Ordner ist nicht leer.",
        K::NotADirectory => "Ein Teil des Pfads ist kein Ordner.",
        K::IsADirectory => "Das ist ein Ordner.",
        K::InvalidFilename => "Der Name ist ungültig oder zu lang.",
        K::CrossesDevices => "Das geht nicht über Datenträgergrenzen hinweg.",
        K::ResourceBusy => "Die Datei wird gerade verwendet.",
        K::FileTooLarge => "Die Datei ist für diesen Datenträger zu groß.",
        K::TimedOut => "Zeitüberschreitung.",
        K::Interrupted => "Der Vorgang wurde unterbrochen.",
        K::Unsupported => "Das unterstützt dieser Datenträger nicht.",
        K::InvalidInput => match e.get_ref().map(ToString::to_string).as_deref() {
            Some("a folder cannot be copied or moved into itself") => {
                "Ein Ordner kann nicht in sich selbst kopiert oder verschoben werden."
            }
            _ => "Ungültige Angabe.",
        },
        _ => return format!("Unerwarteter Fehler ({e})."),
    };
    text.to_owned()
}

pub fn trash_text(e: &TrashError) -> String {
    match e {
        TrashError::Io(e) => io_text(e),
        TrashError::NoTrashDir(_) => "Auf diesem Datenträger gibt es keinen Papierkorb.".to_owned(),
        TrashError::InsideTrash => "Die Datei liegt bereits im Papierkorb.".to_owned(),
    }
}

pub fn drives_text(e: &DrivesError) -> String {
    match e {
        DrivesError::Unavailable(_) => "Die Laufwerksverwaltung (UDisks) läuft nicht.".to_owned(),
        DrivesError::NotAuthorized(_) => "Keine Berechtigung dafür.".to_owned(),
        DrivesError::Busy(_) => {
            "Das Gerät wird noch verwendet. Schließen Sie die Programme, die darauf zugreifen."
                .to_owned()
        }
        DrivesError::Failed(m) => format!("Der Vorgang ist fehlgeschlagen ({m})."),
    }
}

pub fn launch_text(e: &LaunchError) -> String {
    match e {
        LaunchError::Exec(_) => "Der Programmaufruf ist fehlerhaft.".to_owned(),
        LaunchError::NeedsDBusActivation(_) => {
            "Das Programm lässt sich nur über D-Bus starten.".to_owned()
        }
        LaunchError::NoTerminal => "Es ist kein Terminal installiert.".to_owned(),
        LaunchError::UnknownAction(_) => "Unbekannte Programmaktion.".to_owned(),
        LaunchError::Spawn(e) => format!("Das Programm startet nicht: {}", io_text(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_errors_read_german() {
        let e = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(io_text(&e), "Zugriff verweigert.");
        let e = io::Error::from_raw_os_error(28);
        assert!(io_text(&e).contains("kein Platz"));
        let e = io::Error::new(
            io::ErrorKind::InvalidInput,
            "a folder cannot be copied or moved into itself",
        );
        assert!(io_text(&e).contains("in sich selbst"));
        let e = io::Error::other("seltsam");
        assert!(io_text(&e).starts_with("Unerwarteter Fehler"));
    }

    #[test]
    fn library_errors_read_german() {
        assert!(trash_text(&TrashError::InsideTrash).contains("Papierkorb"));
        assert!(drives_text(&DrivesError::Busy(String::new())).contains("verwendet"));
        assert!(launch_text(&LaunchError::NoTerminal).contains("Terminal"));
    }
}

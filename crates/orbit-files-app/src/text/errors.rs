// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Texts for the errors of the libraries below, whose own messages
//! are English and meant for logs.

use std::io;

use orbit_files::drives::DrivesError;
use orbit_files::trash::TrashError;
use orbit_i18n::tr;
use orbit_xdg::LaunchError;

/// The usual reasons by error kind; the raw OS text follows for the rest.
pub fn io_text(e: &io::Error) -> String {
    use io::ErrorKind as K;
    let text = match e.kind() {
        K::NotFound => tr("Die Datei oder der Ordner existiert nicht (mehr)."),
        K::PermissionDenied => tr("Zugriff verweigert."),
        K::AlreadyExists => tr("Es gibt bereits eine Datei mit diesem Namen."),
        K::StorageFull => tr("Auf dem Datenträger ist kein Platz mehr frei."),
        K::QuotaExceeded => tr("Das Speicherkontingent ist erschöpft."),
        K::ReadOnlyFilesystem => tr("Der Datenträger ist schreibgeschützt."),
        K::DirectoryNotEmpty => tr("Der Ordner ist nicht leer."),
        K::NotADirectory => tr("Ein Teil des Pfads ist kein Ordner."),
        K::IsADirectory => tr("Das ist ein Ordner."),
        K::InvalidFilename => tr("Der Name ist ungültig oder zu lang."),
        K::CrossesDevices => tr("Das geht nicht über Datenträgergrenzen hinweg."),
        K::ResourceBusy => tr("Die Datei wird gerade verwendet."),
        K::FileTooLarge => tr("Die Datei ist für diesen Datenträger zu groß."),
        K::TimedOut => tr("Zeitüberschreitung."),
        K::Interrupted => tr("Der Vorgang wurde unterbrochen."),
        K::Unsupported => tr("Das unterstützt dieser Datenträger nicht."),
        K::InvalidInput => match e.get_ref().map(ToString::to_string).as_deref() {
            Some("a folder cannot be copied or moved into itself") => {
                tr("Ein Ordner kann nicht in sich selbst kopiert oder verschoben werden.")
            }
            _ => tr("Ungültige Angabe."),
        },
        _ => return tr!("Unerwarteter Fehler ({e}).", e = e),
    };
    text.to_owned()
}

pub fn trash_text(e: &TrashError) -> String {
    match e {
        TrashError::Io(e) => io_text(e),
        TrashError::NoTrashDir(_) => {
            tr("Auf diesem Datenträger gibt es keinen Papierkorb.").to_owned()
        }
        TrashError::InsideTrash => tr("Die Datei liegt bereits im Papierkorb.").to_owned(),
    }
}

pub fn drives_text(e: &DrivesError) -> String {
    match e {
        DrivesError::Unavailable(_) => {
            tr("Die Laufwerksverwaltung (UDisks) läuft nicht.").to_owned()
        }
        DrivesError::NotAuthorized(_) => tr("Keine Berechtigung dafür.").to_owned(),
        DrivesError::Busy(_) => tr(
            "Das Gerät wird noch verwendet. Erst die Programme schließen, die darauf zugreifen.",
        )
        .to_owned(),
        DrivesError::Failed(m) => tr!("Der Vorgang ist fehlgeschlagen ({m}).", m = m),
    }
}

pub fn launch_text(e: &LaunchError) -> String {
    match e {
        LaunchError::Exec(_) => tr("Der Programmaufruf ist fehlerhaft.").to_owned(),
        LaunchError::NeedsDBusActivation(_) => {
            tr("Das Programm lässt sich nur über D-Bus starten.").to_owned()
        }
        LaunchError::NoTerminal => tr("Es ist kein Terminal installiert.").to_owned(),
        LaunchError::UnknownAction(_) => tr("Unbekannte Programmaktion.").to_owned(),
        LaunchError::NoProgram(kind) => {
            tr!("Für Dateien der Art {typ} fehlt ein Programm.", typ = kind)
        }
        LaunchError::Spawn(e) => tr!("Das Programm startet nicht: {grund}", grund = io_text(e)),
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

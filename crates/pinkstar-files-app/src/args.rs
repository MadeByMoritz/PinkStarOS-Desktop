// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Command line: places to open and options for measurements.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::location::{self, Location};

pub const USAGE: &str = "\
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

/// A place to open and the entries to select in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    pub location: Location,
    pub select: Vec<OsString>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Options {
    pub starts: Vec<Start>,
    pub stats: bool,
    pub quit_after: Option<Duration>,
    pub help: bool,
    /// Show made-up drives instead of asking UDisks2, for screenshots
    /// and tests on machines without removable media.
    pub mock_drives: bool,
}

/// A start for `input`: folders open, files open their folder with the
/// file selected. Missing paths are an error, so a typo does not silently
/// show the home folder.
fn start_for(input: &str, cwd: &Path, home: &Path, select: bool) -> Result<Start, String> {
    let location = location::parse(input, cwd, home)
        .ok_or_else(|| format!("„{input}“ ist keine lokale Adresse"))?;
    let Location::Dir(path) = &location else {
        return Ok(Start {
            location,
            select: Vec::new(),
        });
    };
    let meta = std::fs::metadata(path).map_err(|_| format!("„{input}“ gibt es nicht"))?;
    if meta.is_dir() && !select {
        return Ok(Start {
            location,
            select: Vec::new(),
        });
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(Start {
            location,
            select: Vec::new(),
        });
    };
    Ok(Start {
        location: Location::Dir(parent.to_path_buf()),
        select: vec![name.to_os_string()],
    })
}

pub fn parse(
    args: impl IntoIterator<Item = String>,
    cwd: &Path,
    home: &Path,
) -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = args.into_iter();
    let mut only_paths = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            _ if only_paths => o.starts.push(start_for(&a, cwd, home, false)?),
            "--" => only_paths = true,
            "-h" | "--help" => o.help = true,
            "--stats" => o.stats = true,
            "--mock-drives" => o.mock_drives = true,
            "--select" => {
                let v = args.next().ok_or("--select braucht eine Datei")?;
                o.starts.push(start_for(&v, cwd, home, true)?);
            }
            "--quit-after" => {
                let v = args.next().ok_or("--quit-after braucht Millisekunden")?;
                let ms = v.parse().map_err(|_| format!("ungültige Dauer: {v}"))?;
                o.quit_after = Some(Duration::from_millis(ms));
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unbekannte Option {s}"));
            }
            _ => o.starts.push(start_for(&a, cwd, home, false)?),
        }
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn opens_folders_and_selects_files() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let d = dir.path();
        std::fs::create_dir(d.join("Bilder")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(d.join("a.txt"), b"").unwrap_or_else(|e| panic!("{e}"));
        let o =
            parse(args(&["Bilder", "a.txt", "trash:///"]), d, d).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.starts.len(), 3);
        assert_eq!(o.starts[0].location, Location::Dir(d.join("Bilder")));
        assert!(o.starts[0].select.is_empty());
        assert_eq!(o.starts[1].location, Location::Dir(d.to_path_buf()));
        assert_eq!(o.starts[1].select, [OsString::from("a.txt")]);
        assert_eq!(o.starts[2].location, Location::Trash);
        let o = parse(args(&["--select", "Bilder"]), d, d).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.starts[0].select, [OsString::from("Bilder")]);
    }

    #[test]
    fn reads_options_and_rejects_nonsense() {
        let d = Path::new("/");
        let o = parse(args(&["--stats", "--quit-after", "1500"]), d, d)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(o.stats && o.starts.is_empty() && !o.mock_drives);
        assert!(parse(args(&["--mock-drives"]), d, d).is_ok_and(|o| o.mock_drives));
        assert_eq!(o.quit_after, Some(Duration::from_millis(1500)));
        assert!(parse(args(&["-h"]), d, d).is_ok_and(|o| o.help));
        assert!(parse(args(&["--laut"]), d, d).is_err());
        assert!(parse(args(&["--quit-after", "bald"]), d, d).is_err());
        assert!(parse(args(&["/gibt/es/nicht"]), d, d).is_err());
        assert!(parse(args(&["sftp://host/x"]), d, d).is_err());
    }
}

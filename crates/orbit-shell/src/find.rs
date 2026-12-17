// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the start menu finds besides programs: settings, for which the
//! settings program is asked, and files, whose names are read from the disk
//! as long as the text stands. Nothing is kept, written down or sent
//! anywhere.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use orbit_files::cancel::CancelToken;
use orbit_files::info::FileKind;
use orbit_files::search::{Search, SearchOptions};
use orbit_xdg::mime::GuessMode;
use orbit_xdg::{BaseDirs, MimeDb};

/// Files shown at most.
pub const FILES_SHOWN: usize = 6;
/// Shorter texts find too much to be of use.
const SHORTEST: usize = 2;
/// While somebody types, only the last text is looked for.
const TYPING: Duration = Duration::from_millis(150);
/// The first files are shown after this long, the best ones at the end.
const FIRST_LOOK: Duration = Duration::from_millis(350);
/// Looking for longer helps nobody who waits at the menu.
const LONGEST: Duration = Duration::from_secs(5);
/// Hits kept for choosing the best.
const KEPT: usize = 2000;

/// What to look for, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub query: String,
    pub settings: bool,
    /// Empty: no files.
    pub folders: Vec<PathBuf>,
}

/// A page or row of the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingHit {
    /// Argument for the settings program.
    pub target: String,
    pub icon: String,
    pub label: String,
    /// The page it is on.
    pub page: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHit {
    pub path: PathBuf,
    /// Names of icons, the most fitting first.
    pub icons: Vec<String>,
}

/// What was found for `query` so far; replaces what came before.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub query: String,
    pub settings: Vec<SettingHit>,
    pub files: Vec<FileHit>,
}

/// A line of `orbit-settings --search`.
fn read_line(line: &str) -> Option<SettingHit> {
    let mut parts = line.split('\t').map(str::to_owned);
    let hit = SettingHit {
        target: parts.next().filter(|t| !t.is_empty())?,
        icon: parts.next()?,
        label: parts.next()?,
        page: parts.next()?,
    };
    Some(hit)
}

fn settings(query: &str) -> Vec<SettingHit> {
    let out = Command::new("orbit-settings")
        // One argument, so a text like `--demo` stays a text.
        .args(["--search", query])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(read_line)
            .collect(),
        Ok(_) => Vec::new(),
        Err(e) => {
            tracing::debug!(error = %e, "settings are not searched");
            Vec::new()
        }
    }
}

/// How well a name fits, smaller is better; `None` if a word is missing.
/// What lies deeper comes later among equals.
fn rank(path: &Path, words: &[String]) -> Option<(u8, usize, usize)> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    if !words.iter().all(|w| name.contains(w.as_str())) {
        return None;
    }
    let first = words.first()?;
    let stem = name.split('.').next().unwrap_or_default();
    let quality = if name == *first || stem == first {
        0
    } else if name.starts_with(first.as_str()) {
        1
    } else if name
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(first.as_str()))
    {
        2
    } else {
        3
    };
    Some((quality, path.components().count(), name.len()))
}

type Ranked = ((u8, usize, usize), PathBuf, FileKind);

fn top(hits: &mut [Ranked], mime: &MimeDb) -> Vec<FileHit> {
    hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    hits.iter()
        .take(FILES_SHOWN)
        .map(|(_, path, kind)| FileHit {
            path: path.clone(),
            icons: icons(path, *kind, mime),
        })
        .collect()
}

fn icons(path: &Path, kind: FileKind, mime: &MimeDb) -> Vec<String> {
    if kind == FileKind::Directory {
        return vec!["folder".into()];
    }
    // Through a link, to what would be opened.
    let Ok(meta) = std::fs::metadata(path) else {
        return vec!["text-x-generic".into()];
    };
    let kind = mime.guess_path(path, &meta, GuessMode::NameOnly);
    mime.icon_names(&kind)
}

/// Searches the folders and hands in the best hits, first after a short
/// while and then at the end. `tell` returns false once nobody listens.
fn files(
    folders: &[PathBuf],
    words: &[String],
    mime: &MimeDb,
    cancel: &CancelToken,
    tell: &dyn Fn(Vec<FileHit>) -> bool,
) {
    // The longest word leaves the fewest names to look at closely.
    let Some(longest) = words.iter().max_by_key(|w| w.len()) else {
        return;
    };
    let started = Instant::now();
    let until = started + LONGEST;
    let mut hits: Vec<Ranked> = Vec::new();
    let mut shown = false;
    for folder in folders {
        let mut options = SearchOptions::new(longest);
        options.skip_caches = true;
        options.until = Some(until);
        for hit in Search::new(folder, options, cancel.clone()) {
            if let Some(r) = rank(&hit.path, words) {
                hits.push((r, hit.path, hit.kind));
            }
            if !shown && !hits.is_empty() && started.elapsed() >= FIRST_LOOK {
                shown = true;
                if !tell(top(&mut hits, mime)) {
                    return;
                }
            }
            if hits.len() >= KEPT {
                break;
            }
        }
    }
    tell(top(&mut hits, mime));
}

type Listener = Arc<Mutex<Option<Box<dyn Fn(Found) -> bool + Send>>>>;

/// One search at a time; a new one ends the one before.
#[derive(Default)]
pub struct Finder {
    listener: Listener,
    /// Ends the search that runs: somebody typed on or closed the menu.
    running: Option<CancelToken>,
    mime: Arc<OnceLock<MimeDb>>,
}

/// Takes what is found, from another thread.
#[derive(Clone)]
pub struct FoundListener(Listener);

impl FoundListener {
    pub fn set(&self, f: impl Fn(Found) -> bool + Send + 'static) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(f));
    }
}

impl Finder {
    pub fn listener(&self) -> FoundListener {
        FoundListener(Arc::clone(&self.listener))
    }

    /// Looks for something else from now on, or for nothing.
    pub fn find(&mut self, wanted: Option<Wanted>) {
        if let Some(old) = self.running.take() {
            old.cancel();
        }
        let Some(wanted) = wanted.filter(|w| w.query.trim().chars().count() >= SHORTEST) else {
            return;
        };
        let cancel = CancelToken::new();
        self.running = Some(cancel.clone());
        let (listener, mime) = (Arc::clone(&self.listener), Arc::clone(&self.mime));
        let spawned = std::thread::Builder::new()
            .name("orbit-find".into())
            .spawn(move || look(&wanted, &cancel, &listener, &mime));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "only programs are found");
        }
    }
}

fn look(wanted: &Wanted, cancel: &CancelToken, listener: &Listener, mime: &OnceLock<MimeDb>) {
    std::thread::sleep(TYPING);
    if cancel.is_cancelled() {
        return;
    }
    let mut found = Found {
        query: wanted.query.clone(),
        ..Found::default()
    };
    let tell = |found: &Found| {
        let guard = listener.lock().unwrap_or_else(PoisonError::into_inner);
        !cancel.is_cancelled() && guard.as_ref().is_some_and(|f| f(found.clone()))
    };
    if wanted.settings {
        found.settings = settings(wanted.query.trim());
        if !found.settings.is_empty() && !tell(&found) {
            return;
        }
    }
    if wanted.folders.is_empty() {
        return;
    }
    let words: Vec<String> = wanted
        .query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let mime = mime.get_or_init(|| MimeDb::load(&BaseDirs::from_process()));
    files(&wanted.folders, &words, mime, cancel, &|files| {
        let mut now = found.clone();
        now.files = files;
        tell(&now)
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn lines_of_the_settings_are_read() {
        let hit = read_line("ton\tpreferences-desktop-sound\tTon\tTon").unwrap();
        assert_eq!((hit.target.as_str(), hit.label.as_str()), ("ton", "Ton"));
        assert_eq!(read_line("ton\ticon"), None);
        assert_eq!(read_line(""), None);
    }

    #[test]
    fn better_names_come_first() {
        let mut all: Vec<&str> = vec![
            "/h/a/Meine Rechnung.pdf",
            "/h/Abrechnung.pdf",
            "/h/tief/unten/Rechnung.pdf",
            "/h/Rechnungen",
            "/h/Brief.txt",
        ];
        let w = words("rechnung");
        all.retain(|p| rank(Path::new(p), &w).is_some());
        all.sort_by_key(|p| rank(Path::new(p), &w));
        assert_eq!(
            all,
            [
                "/h/tief/unten/Rechnung.pdf",
                "/h/Rechnungen",
                "/h/a/Meine Rechnung.pdf",
                "/h/Abrechnung.pdf"
            ]
        );
        assert!(rank(Path::new("/h/Rechnung 2026.pdf"), &words("2026 rech")).is_some());
        assert!(rank(Path::new("/h/Rechnung 2025.pdf"), &words("2026 rech")).is_none());
    }

    fn wanted(query: &str, dir: &Path) -> Option<Wanted> {
        Some(Wanted {
            query: query.into(),
            settings: false,
            folders: vec![dir.to_path_buf()],
        })
    }

    #[test]
    fn only_the_last_text_is_answered() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Rechnungen")).unwrap();
        std::fs::write(dir.path().join("Rechner.txt"), "x").unwrap();
        let mut finder = Finder::default();
        let (tx, rx) = mpsc::channel();
        finder.listener().set(move |f| tx.send(f).is_ok());
        finder.find(wanted("rechnung", dir.path()));
        finder.find(wanted("r", dir.path()));
        finder.find(wanted("rechner", dir.path()));
        let found = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(found.query, "rechner");
        assert_eq!(found.files.len(), 1);
        assert_eq!(found.files[0].path, dir.path().join("Rechner.txt"));
        finder.find(None);
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
    }
}

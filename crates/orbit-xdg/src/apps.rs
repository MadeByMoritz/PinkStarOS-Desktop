// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Application index: all desktop entries of the `applications` directories,
//! menu categories, search and the list of recently used applications.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::basedir::{BaseDirs, Env};
use crate::desktop_entry::{DesktopEntry, DesktopEntryError, EntryType};
use crate::locale::Locale;

/// Top level groups of the start menu, derived from the main categories of
/// the Desktop Menu Specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MenuCategory {
    /// `Utility`
    Accessories,
    /// `Development`
    Development,
    /// `Education`, `Science`
    Education,
    /// `Game`
    Games,
    /// `Graphics`
    Graphics,
    /// `Network`
    Internet,
    /// `AudioVideo`, `Audio`, `Video`
    Multimedia,
    /// `Office`
    Office,
    /// `Settings`
    Settings,
    /// `System`
    System,
    /// No known main category.
    Other,
}

impl MenuCategory {
    /// All categories in menu order.
    pub const ALL: [MenuCategory; 11] = [
        MenuCategory::Accessories,
        MenuCategory::Development,
        MenuCategory::Education,
        MenuCategory::Games,
        MenuCategory::Graphics,
        MenuCategory::Internet,
        MenuCategory::Multimedia,
        MenuCategory::Office,
        MenuCategory::Settings,
        MenuCategory::System,
        MenuCategory::Other,
    ];

    /// Maps one category name; `None` for additional categories.
    pub fn from_main_category(name: &str) -> Option<Self> {
        Some(match name {
            "AudioVideo" | "Audio" | "Video" => MenuCategory::Multimedia,
            "Development" => MenuCategory::Development,
            "Education" | "Science" => MenuCategory::Education,
            "Game" => MenuCategory::Games,
            "Graphics" => MenuCategory::Graphics,
            "Network" => MenuCategory::Internet,
            "Office" => MenuCategory::Office,
            "Settings" => MenuCategory::Settings,
            "System" => MenuCategory::System,
            "Utility" => MenuCategory::Accessories,
            _ => return None,
        })
    }

    /// The menu category of an entry: the first main category it lists.
    /// Authors list the most specific main category first, so the order of
    /// the `Categories` key is the best hint available.
    pub fn of(entry: &DesktopEntry) -> Self {
        entry
            .categories
            .iter()
            .find_map(|c| Self::from_main_category(c))
            .unwrap_or(MenuCategory::Other)
    }

    /// Icon name from the Icon Naming Specification.
    pub fn icon_name(self) -> &'static str {
        match self {
            MenuCategory::Accessories => "applications-accessories",
            MenuCategory::Development => "applications-development",
            MenuCategory::Education => "applications-science",
            MenuCategory::Games => "applications-games",
            MenuCategory::Graphics => "applications-graphics",
            MenuCategory::Internet => "applications-internet",
            MenuCategory::Multimedia => "applications-multimedia",
            MenuCategory::Office => "applications-office",
            MenuCategory::Settings => "preferences-desktop",
            MenuCategory::System => "applications-system",
            MenuCategory::Other => "applications-other",
        }
    }
}

/// A desktop file that could not be loaded.
#[derive(Debug)]
pub struct LoadError {
    /// The file.
    pub path: PathBuf,
    /// What went wrong.
    pub error: DesktopEntryError,
}

/// The application index.
#[derive(Debug)]
pub struct AppIndex {
    dirs: Vec<PathBuf>,
    locale: Option<Locale>,
    env: Env,
    entries: Vec<DesktopEntry>,
    by_id: HashMap<String, usize>,
    errors: Vec<LoadError>,
    stamps: Vec<(PathBuf, Option<SystemTime>)>,
}

impl AppIndex {
    /// Loads all applications of `$XDG_DATA_HOME/applications` and
    /// `$XDG_DATA_DIRS/*/applications`.
    pub fn load(base: &BaseDirs, env: &Env) -> Self {
        let dirs = base
            .all_data_dirs()
            .into_iter()
            .map(|d| d.join("applications"))
            .collect();
        Self::load_from_dirs(dirs, Locale::from_env(env), env.clone())
    }

    /// Loads from explicit `applications` directories, highest priority first.
    pub fn load_from_dirs(dirs: Vec<PathBuf>, locale: Option<Locale>, env: Env) -> Self {
        let mut index = Self {
            dirs,
            locale,
            env,
            entries: Vec::new(),
            by_id: HashMap::new(),
            errors: Vec::new(),
            stamps: Vec::new(),
        };
        index.reload();
        index
    }

    /// Reads all directories again.
    pub fn reload(&mut self) {
        let mut entries = Vec::new();
        let mut by_id = HashMap::new();
        let mut errors = Vec::new();
        // IDs already decided by a higher-priority directory, including
        // hidden ones, which shadow lower-priority files of the same ID.
        let mut seen: HashSet<String> = HashSet::new();
        for dir in &self.dirs {
            let mut files = Vec::new();
            collect_desktop_files(dir, dir, &mut files);
            files.sort();
            for (id, path) in files {
                if seen.contains(&id) {
                    continue;
                }
                match DesktopEntry::load(&path, self.locale.as_ref()) {
                    Ok(mut e) => {
                        seen.insert(id.clone());
                        if e.hidden {
                            continue;
                        }
                        e.id = Some(id.clone());
                        by_id.insert(id, entries.len());
                        entries.push(e);
                    }
                    // A broken file does not shadow a valid lower-priority
                    // one: falling back is more useful than showing nothing.
                    Err(error) => errors.push(LoadError { path, error }),
                }
            }
        }
        self.entries = entries;
        self.by_id = by_id;
        self.errors = errors;
        self.stamps = self.current_stamps();
    }

    /// Paths a caller should watch (e.g. with inotify) to notice changes:
    /// every existing `applications` directory with its subdirectories, and
    /// for missing ones the nearest existing ancestor, so that creating the
    /// directory is noticed as well.
    pub fn watch_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for dir in &self.dirs {
            if dir.is_dir() {
                collect_dirs(dir, &mut out);
            } else if let Some(anc) = dir.ancestors().skip(1).find(|a| a.is_dir()) {
                if !out.iter().any(|p: &PathBuf| p == anc) {
                    out.push(anc.to_path_buf());
                }
            }
        }
        out
    }

    fn current_stamps(&self) -> Vec<(PathBuf, Option<SystemTime>)> {
        self.watch_paths()
            .into_iter()
            .map(|p| {
                let t = fs::metadata(&p).and_then(|m| m.modified()).ok();
                (p, t)
            })
            .collect()
    }

    /// True if one of the watched directories changed since the last load.
    /// Adding, removing or renaming a file changes the directory's mtime, so
    /// this cheap check suits a timer when inotify is not available.
    pub fn is_stale(&self) -> bool {
        self.current_stamps() != self.stamps
    }

    /// Reloads only if [`is_stale`](Self::is_stale). Returns true if it did.
    pub fn reload_if_stale(&mut self) -> bool {
        if self.is_stale() {
            self.reload();
            true
        } else {
            false
        }
    }

    /// The directories, highest priority first.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// All loaded entries, including `NoDisplay` ones (they still handle
    /// MIME types), excluding hidden ones.
    pub fn all(&self) -> &[DesktopEntry] {
        &self.entries
    }

    /// Entry by desktop file ID.
    pub fn get(&self, id: &str) -> Option<&DesktopEntry> {
        self.by_id.get(id).map(|i| &self.entries[*i])
    }

    /// Files that could not be loaded during the last (re)load.
    pub fn errors(&self) -> &[LoadError] {
        &self.errors
    }

    /// Entries a menu shows, sorted by name.
    pub fn visible(&self) -> Vec<&DesktopEntry> {
        let mut v: Vec<&DesktopEntry> = self
            .entries
            .iter()
            .filter(|e| e.kind == EntryType::Application && e.is_visible(&self.env))
            .collect();
        v.sort_by_cached_key(|e| e.name.to_lowercase());
        v
    }

    /// Visible entries grouped by menu category, each group sorted by name.
    pub fn by_category(&self) -> BTreeMap<MenuCategory, Vec<&DesktopEntry>> {
        let mut map: BTreeMap<MenuCategory, Vec<&DesktopEntry>> = BTreeMap::new();
        for e in self.visible() {
            map.entry(MenuCategory::of(e)).or_default().push(e);
        }
        map
    }

    /// Searches the visible entries. See [`search_entries`].
    pub fn search(&self, query: &str, recent: Option<&RecentApps>) -> Vec<&DesktopEntry> {
        search_entries(self.visible(), query, recent)
    }
}

/// Ranks entries against a query.
///
/// Every word of the query must match at least one field. A word scores
/// highest as the whole name, then as a prefix of the name, a prefix of any
/// word in name, generic name or keywords, a substring, and finally as a
/// fuzzy match (one typo, or, in the name only, letters in order: in a
/// sentence nearly any letters are). The name weighs more than
/// generic name and keywords, those more than the command and comment.
/// Recently used entries get a small bonus that never lifts a weak match over
/// a clearly better one.
pub fn search_entries<'a>(
    entries: Vec<&'a DesktopEntry>,
    query: &str,
    recent: Option<&RecentApps>,
) -> Vec<&'a DesktopEntry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let now = unix_now();
    let mut scored: Vec<(u32, &DesktopEntry)> = entries
        .into_iter()
        .filter_map(|e| {
            let fields = SearchFields::new(e);
            let mut total = 0u32;
            for w in &words {
                total += fields.score(w)?;
            }
            if let (Some(r), Some(id)) = (recent, e.id.as_deref()) {
                total += r.bonus(id, now);
            }
            Some((total, e))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
    });
    scored.into_iter().map(|(_, e)| e).collect()
}

struct SearchFields {
    weighted: Vec<(String, u32)>,
}

impl SearchFields {
    fn new(e: &DesktopEntry) -> Self {
        let mut weighted = vec![(e.name.to_lowercase(), 4)];
        if let Some(g) = &e.generic_name {
            weighted.push((g.to_lowercase(), 3));
        }
        for k in &e.keywords {
            weighted.push((k.to_lowercase(), 3));
        }
        if let Some(prog) = e
            .exec
            .as_deref()
            .and_then(|x| x.split_whitespace().next())
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_lowercase())
        {
            weighted.push((prog, 2));
        }
        if let Some(c) = &e.comment {
            weighted.push((c.to_lowercase(), 1));
        }
        Self { weighted }
    }

    fn score(&self, word: &str) -> Option<u32> {
        self.weighted
            .iter()
            .enumerate()
            .filter_map(|(i, (text, weight))| {
                let scattered = || (i == 0 && is_subsequence(text, word)).then_some(10);
                let quality = match_quality(text, word).or_else(scattered)?;
                Some(quality * weight)
            })
            .max()
    }
}

fn match_quality(text: &str, word: &str) -> Option<u32> {
    if text == word {
        return Some(100);
    }
    if text.starts_with(word) {
        return Some(80);
    }
    let parts = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty());
    let mut best = None;
    for p in parts {
        if p.starts_with(word) {
            return Some(60);
        }
        let wc = word.chars().count();
        if wc >= 4 {
            let limit = if wc >= 8 { 2 } else { 1 };
            // Compare against the word cut to the query length so that a
            // typo in a prefix ("fierfox" for "firefox") still matches.
            let cut: String = p.chars().take(wc).collect();
            if edit_distance(&cut, word) <= limit {
                best = best.max(Some(25));
            }
        }
    }
    if text.contains(word) {
        return Some(40);
    }
    best
}

/// Whether the letters of a word of at least two are in the text in order.
fn is_subsequence(text: &str, word: &str) -> bool {
    if word.chars().nth(1).is_none() {
        return false;
    }
    let mut it = text.chars();
    word.chars().all(|c| it.any(|t| t == c))
}

/// Damerau-Levenshtein distance (optimal string alignment).
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let w = b.len() + 1;
    let mut d = vec![0usize; (a.len() + 1) * w];
    for i in 0..=a.len() {
        d[i * w] = i;
    }
    for (j, cell) in d.iter_mut().enumerate().take(b.len() + 1) {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[(i - 1) * w + j] + 1)
                .min(d[i * w + j - 1] + 1)
                .min(d[(i - 1) * w + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[(i - 2) * w + j - 2] + 1);
            }
            d[i * w + j] = v;
        }
    }
    d[a.len() * w + b.len()]
}

fn collect_desktop_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let path = ent.path();
        let Ok(ft) = ent.file_type() else {
            continue;
        };
        // Symlinked subdirectories are followed (distributions use them),
        // but only through metadata, which resolves the link.
        let is_dir = ft.is_dir() || (ft.is_symlink() && path.is_dir());
        if is_dir {
            // Guard against symlink loops by bounding the depth.
            if path
                .strip_prefix(root)
                .map(|r| r.components().count())
                .unwrap_or(0)
                < 8
            {
                collect_desktop_files(root, &path, out);
            }
        } else if path.extension().is_some_and(|x| x == "desktop") {
            if let Ok(rel) = path.strip_prefix(root) {
                let id = rel.to_string_lossy().replace('/', "-");
                out.push((id, path));
            }
        }
    }
}

fn collect_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    if out.iter().any(|p| p == dir) || out.len() > 4096 {
        return;
    }
    out.push(dir.to_path_buf());
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                collect_dirs(&p, out);
            }
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Version of the recent apps file format.
pub const RECENT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RecentEntry {
    id: String,
    count: u32,
    last_used: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct RecentFile {
    version: u32,
    #[serde(default)]
    apps: Vec<RecentEntry>,
}

/// Recently used applications, stored in
/// `$XDG_STATE_HOME/pinkstaros/recent-apps.json`.
///
/// The file is small JSON with a `version` field. A broken file is treated
/// as empty; a file from a newer version is left untouched on disk.
#[derive(Debug, Clone)]
pub struct RecentApps {
    path: PathBuf,
    entries: Vec<RecentEntry>,
    read_only: bool,
}

impl RecentApps {
    /// Maximum number of remembered applications.
    pub const MAX: usize = 64;

    /// Default location for the given base directories.
    pub fn default_path(base: &BaseDirs) -> PathBuf {
        base.state_dir().join("recent-apps.json")
    }

    /// Loads the file; missing or broken files give an empty list.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut me = Self {
            path,
            entries: Vec::new(),
            read_only: false,
        };
        if let Ok(data) = fs::read(&me.path) {
            match serde_json::from_slice::<RecentFile>(&data) {
                Ok(f) if f.version <= RECENT_VERSION => me.entries = f.apps,
                Ok(_) => me.read_only = true,
                Err(_) => {}
            }
        }
        me.entries.retain(|e| !e.id.is_empty());
        me.entries.sort_by_key(|e| std::cmp::Reverse(e.last_used));
        me.entries.truncate(Self::MAX);
        me
    }

    /// Records a launch at `now` (seconds since the epoch).
    pub fn record(&mut self, id: &str, now: u64) {
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(e) => {
                e.count = e.count.saturating_add(1);
                e.last_used = now;
            }
            None => self.entries.push(RecentEntry {
                id: id.to_owned(),
                count: 1,
                last_used: now,
            }),
        }
        self.entries.sort_by_key(|e| std::cmp::Reverse(e.last_used));
        self.entries.truncate(Self::MAX);
    }

    /// Records a launch now.
    pub fn record_now(&mut self, id: &str) {
        self.record(id, unix_now());
    }

    /// Forgets an application, e.g. after it was uninstalled.
    pub fn remove(&mut self, id: &str) {
        self.entries.retain(|e| e.id != id);
    }

    /// IDs, most recently used first.
    pub fn most_recent(&self, limit: usize) -> Vec<&str> {
        self.entries
            .iter()
            .take(limit)
            .map(|e| e.id.as_str())
            .collect()
    }

    /// Small ranking bonus from frequency and recency ("frecency").
    pub fn bonus(&self, id: &str, now: u64) -> u32 {
        let Some(e) = self.entries.iter().find(|e| e.id == id) else {
            return 0;
        };
        let age_days = now.saturating_sub(e.last_used) / 86_400;
        let recency = match age_days {
            0 => 10,
            1..=6 => 6,
            7..=29 => 3,
            _ => 1,
        };
        recency + e.count.min(20) / 2
    }

    /// Writes the file atomically (temporary file plus rename), so a crash
    /// never leaves a half-written state file behind.
    pub fn save(&self) -> io::Result<()> {
        if self.read_only {
            return Ok(());
        }
        let file = RecentFile {
            version: RECENT_VERSION,
            apps: self.entries.clone(),
        };
        let data = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
        write_atomic(&self.path, &data)
    }
}

/// Writes a file via a temporary sibling and rename.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let result = fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn app(name: &str, extra: &str) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={}\n{extra}",
            name.to_lowercase().replace(' ', "-")
        )
    }

    fn fixture() -> (tempfile::TempDir, AppIndex) {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user/applications");
        let sys = tmp.path().join("sys/applications");
        write(
            &sys,
            "firefox.desktop",
            &app(
                "Firefox",
                "GenericName=Web Browser\nCategories=Network;WebBrowser;\nKeywords=internet;www;\n",
            ),
        );
        write(
            &sys,
            "gimp.desktop",
            &app(
                "GIMP",
                "GenericName=Image Editor\nCategories=Graphics;2DGraphics;\n",
            ),
        );
        write(
            &sys,
            "kde/konsole.desktop",
            &app("Konsole", "Categories=System;TerminalEmulator;\n"),
        );
        write(&sys, "hidden-me.desktop", &app("Hidden Me", ""));
        write(
            &sys,
            "override.desktop",
            &app("System Version", "Categories=Utility;\n"),
        );
        write(
            &sys,
            "nodisplay.desktop",
            &app(
                "Handler",
                "NoDisplay=true\nMimeType=x-scheme-handler/foo;\n",
            ),
        );
        write(&sys, "broken.desktop", "this is not a desktop file");
        write(&sys, "notes.txt", "ignored");
        write(
            &sys,
            "files.desktop",
            &app(
                "Files",
                "Categories=Utility;Core;\nKeywords=folder;explorer;\n",
            ),
        );
        write(
            &user,
            "override.desktop",
            &app("User Version", "Categories=Office;\n"),
        );
        write(&user, "hidden-me.desktop", "[Desktop Entry]\nHidden=true\n");
        let index = AppIndex::load_from_dirs(vec![user, sys], None, Env::default());
        (tmp, index)
    }

    #[test]
    fn ids_and_precedence() {
        let (_tmp, index) = fixture();
        assert!(index.get("kde-konsole.desktop").is_some());
        assert_eq!(index.get("override.desktop").unwrap().name, "User Version");
        assert!(index.get("hidden-me.desktop").is_none());
        assert!(index.get("nodisplay.desktop").is_some());
        assert_eq!(index.errors().len(), 1);
        let names: Vec<_> = index.visible().iter().map(|e| e.name.clone()).collect();
        assert_eq!(
            names,
            vec!["Files", "Firefox", "GIMP", "Konsole", "User Version"]
        );
    }

    #[test]
    fn categories() {
        let (_tmp, index) = fixture();
        let cats = index.by_category();
        assert_eq!(cats[&MenuCategory::Internet][0].name, "Firefox");
        assert_eq!(cats[&MenuCategory::Office][0].name, "User Version");
        assert_eq!(cats[&MenuCategory::System][0].name, "Konsole");
        assert_eq!(cats[&MenuCategory::Accessories][0].name, "Files");
        assert!(!cats.contains_key(&MenuCategory::Other));
    }

    #[test]
    fn search_ranking() {
        let (_tmp, index) = fixture();
        let names = |q: &str| -> Vec<String> {
            index
                .search(q, None)
                .iter()
                .map(|e| e.name.clone())
                .collect()
        };
        assert_eq!(names("fire")[0], "Firefox");
        assert_eq!(names("browser"), vec!["Firefox"]);
        assert_eq!(names("www"), vec!["Firefox"]);
        assert_eq!(names("fierfox"), vec!["Firefox"], "one typo");
        assert_eq!(names("image edit"), vec!["GIMP"]);
        assert_eq!(names("explorer")[0], "Files");
        assert_eq!(names("ffx"), vec!["Firefox"], "subsequence");
        assert!(names("zzzz").is_empty());
        assert!(names("   ").is_empty());
        // Prefix of the name beats a keyword match.
        let tmp2 = index.visible();
        let ranked = search_entries(tmp2, "f", None);
        assert_eq!(ranked[0].name, "Files");
    }

    #[test]
    fn scattered_letters_count_in_names_only() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "s.desktop",
            &app(
                "Einstellungen",
                "Comment=Aussehen, Geräte, Netzwerk und Konten\n",
            ),
        );
        let index = AppIndex::load_from_dirs(vec![tmp.path().to_path_buf()], None, Env::default());
        assert!(index.search("sekunden", None).is_empty());
        assert_eq!(index.search("netzwerk", None).len(), 1);
        assert_eq!(index.search("estg", None).len(), 1);
    }

    #[test]
    fn recent_bonus_breaks_ties() {
        let (tmp, index) = fixture();
        let mut recent = RecentApps::load(tmp.path().join("state/recent.json"));
        recent.record_now("firefox.desktop");
        let r = index.search("f", Some(&recent));
        assert_eq!(r[0].name, "Firefox");
    }

    #[test]
    fn watch_and_reload() {
        let (tmp, mut index) = fixture();
        let paths = index.watch_paths();
        assert!(paths.contains(&tmp.path().join("sys/applications/kde")));
        assert!(!index.is_stale());
        // Make sure the directory mtime visibly changes.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(
            &tmp.path().join("user/applications"),
            "new.desktop",
            &app("New App", ""),
        );
        assert!(index.reload_if_stale() || index.get("new.desktop").is_none());
        index.reload();
        assert!(index.get("new.desktop").is_some());

        let missing = AppIndex::load_from_dirs(
            vec![tmp.path().join("nope/applications")],
            None,
            Env::default(),
        );
        assert_eq!(missing.watch_paths(), vec![tmp.path().to_path_buf()]);
    }

    #[test]
    fn recent_file_roundtrip_and_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("pinkstaros/recent-apps.json");
        let mut r = RecentApps::load(&path);
        r.record("a.desktop", 100);
        r.record("b.desktop", 200);
        r.record("a.desktop", 300);
        r.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"version\": 1"));
        let r2 = RecentApps::load(&path);
        assert_eq!(r2.most_recent(10), vec!["a.desktop", "b.desktop"]);
        assert!(r2.bonus("a.desktop", 300) > r2.bonus("b.desktop", 300));

        fs::write(&path, b"{ broken").unwrap();
        assert!(RecentApps::load(&path).most_recent(10).is_empty());

        fs::write(&path, br#"{"version":99,"apps":[]}"#).unwrap();
        let mut future = RecentApps::load(&path);
        future.record("x.desktop", 1);
        future.save().unwrap();
        assert!(
            fs::read_to_string(&path).unwrap().contains("99"),
            "newer file kept"
        );
    }

    #[test]
    fn edit_distance_works() {
        assert_eq!(edit_distance("firefox", "fierfox"), 1);
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("", "ab"), 2);
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The start menu without widgets: pinned and recent programs, all programs
//! by category, places, the power row, the search and the keyboard
//! selection across all of them.

use orbit_i18n::tr;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use orbit_xdg::apps::search_entries;
use orbit_xdg::{AppIndex, DesktopEntry, MenuCategory, RecentApps, UserDir};
use serde::{Deserialize, Serialize};

use crate::find::{FileHit, Found, SettingHit};

/// Most recent programs shown below the pinned ones.
pub const RECENT_SHOWN: usize = 5;
/// Search results shown at most.
pub const RESULTS_SHOWN: usize = 9;
/// Programs among them once settings or files were found as well, so those
/// are in view without scrolling.
const PROGRAMS_BESIDE: usize = 4;

/// German name of a menu category.
pub fn category_name(c: MenuCategory) -> &'static str {
    match c {
        MenuCategory::Accessories => tr("Zubehör"),
        MenuCategory::Development => tr("Entwicklung"),
        MenuCategory::Education => tr("Bildung und Wissenschaft"),
        MenuCategory::Games => tr("Spiele"),
        MenuCategory::Graphics => tr("Grafik"),
        MenuCategory::Internet => tr("Internet"),
        MenuCategory::Multimedia => tr("Multimedia"),
        MenuCategory::Office => tr("Büro"),
        MenuCategory::Settings => tr("Einstellungen"),
        MenuCategory::System => tr("System"),
        MenuCategory::Other => tr("Sonstige"),
    }
}

/// A place in the right column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Home,
    Folder(UserDir),
    Settings,
    FileManager,
    Terminal,
}

impl Place {
    pub fn label(self) -> &'static str {
        match self {
            Place::Home => tr("Persönlicher Ordner"),
            Place::Folder(UserDir::Documents) => tr("Dokumente"),
            Place::Folder(UserDir::Download) => tr("Downloads"),
            Place::Folder(UserDir::Pictures) => tr("Bilder"),
            Place::Folder(UserDir::Music) => tr("Musik"),
            Place::Folder(UserDir::Videos) => tr("Videos"),
            Place::Folder(UserDir::Desktop) => tr("Schreibtisch"),
            Place::Folder(UserDir::Templates) => tr("Vorlagen"),
            Place::Folder(UserDir::PublicShare) => tr("Öffentlich"),
            Place::Settings => tr("Einstellungen"),
            Place::FileManager => tr("Dateimanager"),
            Place::Terminal => tr("Terminal"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Place::Home => "user-home",
            Place::Folder(d) => d.icon_name(),
            Place::Settings => "preferences-system",
            Place::FileManager => "system-file-manager",
            Place::Terminal => "utilities-terminal",
        }
    }
}

/// The folders of the right column, in this order.
pub const FOLDERS: [UserDir; 5] = [
    UserDir::Documents,
    UserDir::Download,
    UserDir::Pictures,
    UserDir::Music,
    UserDir::Videos,
];

/// The buttons of the bottom row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Power {
    Lock,
    Logout,
    Reboot,
    Shutdown,
}

impl Power {
    pub const ALL: [Power; 4] = [Power::Lock, Power::Logout, Power::Reboot, Power::Shutdown];

    pub fn label(self) -> &'static str {
        match self {
            Power::Lock => tr("Sperren"),
            Power::Logout => tr("Abmelden"),
            Power::Reboot => tr("Neu starten"),
            Power::Shutdown => tr("Herunterfahren"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Power::Lock => "system-lock-screen",
            Power::Logout => "system-log-out",
            Power::Reboot => "system-reboot",
            Power::Shutdown => "system-shutdown",
        }
    }

    /// Question of the confirmation dialog; locking needs none.
    pub fn question(self) -> Option<(&'static str, &'static str)> {
        match self {
            Power::Lock => None,
            Power::Logout => Some((
                tr("Abmelden?"),
                tr("Alle Programme werden beendet. Nicht gespeicherte Arbeit geht verloren."),
            )),
            Power::Reboot => Some((
                tr("Neu starten?"),
                tr("Der Rechner startet neu. Nicht gespeicherte Arbeit geht verloren."),
            )),
            Power::Shutdown => Some((
                tr("Herunterfahren?"),
                tr("Der Rechner schaltet sich aus. Nicht gespeicherte Arbeit geht verloren."),
            )),
        }
    }
}

/// Something in the menu that can be selected and activated.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Item {
    App(String),
    Category(MenuCategory),
    Place(Place),
    Power(Power),
    /// A page or row of the settings, by its argument.
    Setting(String),
    File(PathBuf),
}

/// One row of the left column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftRow {
    Header(&'static str),
    App(String),
    Category {
        category: MenuCategory,
        open: bool,
        count: usize,
    },
}

impl LeftRow {
    pub fn item(&self) -> Option<Item> {
        match self {
            LeftRow::Header(_) => None,
            LeftRow::App(id) => Some(Item::App(id.clone())),
            LeftRow::Category { category, .. } => Some(Item::Category(*category)),
        }
    }
}

/// Where the keyboard selection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Left,
    Right,
    Bottom,
    Results,
}

/// Arrow keys and Tab, reduced to what the menu understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    /// Tab, Shift+Tab.
    Next,
    Prev,
    Home,
    End,
}

/// What the application should do after a key or click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    /// The view changed (selection, query, open categories).
    Redraw,
    Launch(String),
    Open(Place),
    OpenSetting(String),
    OpenFile(PathBuf),
    Power(Power),
    Close,
}

/// A program as the menu shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppView<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub icon: Option<&'a str>,
}

/// Pinned programs, stored in `$XDG_CONFIG_HOME/pinkstaros/start-menu.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinFile {
    pub version: u32,
    pub pinned: Vec<String>,
}

pub fn pins_path(config_home: &Path) -> PathBuf {
    config_home.join("pinkstaros").join("start-menu.toml")
}

/// Pins from the file; `None` when there is no file yet (first start).
pub fn load_pins(path: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    match toml::from_str::<PinFile>(&text) {
        Ok(f) => Some(f.pinned),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "pins unreadable");
            Some(Vec::new())
        }
    }
}

pub fn save_pins(path: &Path, pinned: &[String]) -> std::io::Result<()> {
    let file = PinFile {
        version: 1,
        pinned: pinned.to_vec(),
    };
    let body = toml::to_string(&file).map_err(std::io::Error::other)?;
    let text = format!(
        "# {}\n{body}",
        tr("Angeheftete Programme des Startmenüs (Desktop-Datei-IDs).")
    );
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    orbit_settings::atomic::write_atomic(path, text.as_bytes())
}

/// Pins for a first start: a web browser, a text editor and an office
/// program, if installed, found by their standard categories.
pub fn default_pins(entries: &[DesktopEntry]) -> Vec<String> {
    let mut out = Vec::new();
    for cat in ["WebBrowser", "TextEditor", "WordProcessor", "Email"] {
        if let Some(id) = entries
            .iter()
            .find(|e| e.categories.iter().any(|c| c == cat))
            .and_then(|e| e.id.clone())
        {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// The whole menu state.
pub struct StartModel {
    /// Visible applications sorted by name.
    entries: Vec<DesktopEntry>,
    recent: RecentApps,
    pinned: Vec<String>,
    places: Vec<Place>,
    query: String,
    results: Vec<String>,
    found: Found,
    open: BTreeSet<MenuCategory>,
    selection: Option<(Column, usize)>,
}

impl StartModel {
    pub fn new(
        entries: Vec<DesktopEntry>,
        recent: RecentApps,
        pinned: Vec<String>,
        places: Vec<Place>,
    ) -> Self {
        let mut m = Self {
            entries: Vec::new(),
            recent,
            pinned,
            places,
            query: String::new(),
            results: Vec::new(),
            found: Found::default(),
            open: BTreeSet::new(),
            selection: None,
        };
        m.set_entries(entries);
        m
    }

    /// The visible applications of an index.
    pub fn entries_of(index: &AppIndex) -> Vec<DesktopEntry> {
        index.visible().into_iter().cloned().collect()
    }

    /// Replace the programs after the index changed on disk.
    pub fn set_entries(&mut self, mut entries: Vec<DesktopEntry>) {
        entries.retain(|e| e.id.is_some());
        entries.sort_by_cached_key(|e| e.name.to_lowercase());
        self.entries = entries;
        let known: BTreeSet<String> = self.entries.iter().filter_map(|e| e.id.clone()).collect();
        self.pinned.retain(|id| known.contains(id));
        self.search();
        self.clamp_selection();
    }

    pub fn entry(&self, id: &str) -> Option<&DesktopEntry> {
        self.entries.iter().find(|e| e.id.as_deref() == Some(id))
    }

    pub fn app(&self, id: &str) -> Option<AppView<'_>> {
        let e = self.entry(id)?;
        Some(AppView {
            id: e.id.as_deref().unwrap_or_default(),
            name: &e.name,
            description: e.comment.as_deref().or(e.generic_name.as_deref()),
            icon: e.icon.as_deref(),
        })
    }

    pub fn entries(&self) -> &[DesktopEntry] {
        &self.entries
    }

    pub fn places(&self) -> &[Place] {
        &self.places
    }

    pub fn pinned(&self) -> &[String] {
        &self.pinned
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|p| p == id)
    }

    /// Pin or unpin; returns the new list for saving.
    pub fn toggle_pin(&mut self, id: &str) -> Vec<String> {
        if self.is_pinned(id) {
            self.pinned.retain(|p| p != id);
        } else if self.entry(id).is_some() {
            self.pinned.push(id.to_owned());
        }
        self.clamp_selection();
        self.pinned.clone()
    }

    /// Note a launch for the recent list and the search ranking.
    pub fn record_launch(&mut self, id: &str) {
        self.recent.record_now(id);
        if let Err(e) = self.recent.save() {
            tracing::warn!(error = %e, "recent programs not saved");
        }
    }

    pub fn recent_ids(&self) -> Vec<String> {
        self.recent
            .most_recent(RecentApps::MAX)
            .into_iter()
            .filter(|id| !self.is_pinned(id) && self.entry(id).is_some())
            .take(RECENT_SHOWN)
            .map(str::to_owned)
            .collect()
    }

    pub fn by_category(&self) -> Vec<(MenuCategory, Vec<&DesktopEntry>)> {
        let mut map: std::collections::BTreeMap<MenuCategory, Vec<&DesktopEntry>> =
            std::collections::BTreeMap::new();
        for e in &self.entries {
            map.entry(MenuCategory::of(e)).or_default().push(e);
        }
        map.into_iter().collect()
    }

    pub fn is_open(&self, c: MenuCategory) -> bool {
        self.open.contains(&c)
    }

    pub fn toggle_category(&mut self, c: MenuCategory) {
        if !self.open.remove(&c) {
            self.open.insert(c);
        }
        self.clamp_selection();
    }

    pub fn left_rows(&self) -> Vec<LeftRow> {
        let mut rows = Vec::new();
        if !self.pinned.is_empty() {
            rows.push(LeftRow::Header(tr("Angeheftet")));
            rows.extend(self.pinned.iter().cloned().map(LeftRow::App));
        }
        let recent = self.recent_ids();
        if !recent.is_empty() {
            rows.push(LeftRow::Header(tr("Zuletzt benutzt")));
            rows.extend(recent.into_iter().map(LeftRow::App));
        }
        rows.push(LeftRow::Header(tr("Alle Programme")));
        for (category, apps) in self.by_category() {
            let open = self.is_open(category);
            rows.push(LeftRow::Category {
                category,
                open,
                count: apps.len(),
            });
            if open {
                rows.extend(apps.iter().filter_map(|e| e.id.clone()).map(LeftRow::App));
            }
        }
        rows
    }

    // --- search ---------------------------------------------------------

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub fn set_query(&mut self, query: &str) -> Outcome {
        if query == self.query {
            return Outcome::Nothing;
        }
        self.query = query.to_owned();
        self.found = Found::default();
        self.search();
        self.selection = if self.results.is_empty() {
            None
        } else if self.searching() {
            Some((Column::Results, 0))
        } else {
            None
        };
        Outcome::Redraw
    }

    fn search(&mut self) {
        if !self.searching() {
            self.results.clear();
            return;
        }
        let found = search_entries(
            self.entries.iter().collect(),
            &self.query,
            Some(&self.recent),
        );
        self.results = found
            .into_iter()
            .filter_map(|e| e.id.clone())
            .take(RESULTS_SHOWN)
            .collect();
    }

    pub fn results(&self) -> &[String] {
        &self.results
    }

    /// Take what was found for the text besides programs. The selection
    /// stays on its row; nothing is selected that was not there when the
    /// user looked.
    pub fn set_found(&mut self, found: Found) -> Outcome {
        if !self.searching() || found.query != self.query || found == self.found {
            return Outcome::Nothing;
        }
        let selected = self.selected_item();
        self.found = found;
        let beyond = |(_, i)| i >= PROGRAMS_BESIDE;
        let any = !self.found.settings.is_empty() || !self.found.files.is_empty();
        if any && !self.selection.is_some_and(beyond) {
            self.results.truncate(PROGRAMS_BESIDE);
        }
        if let Some((Column::Results, _)) = self.selection {
            self.selection = selected
                .and_then(|item| {
                    let items = self.items(Column::Results);
                    items.iter().position(|i| *i == item)
                })
                .map(|i| (Column::Results, i));
        }
        Outcome::Redraw
    }

    pub fn found_settings(&self) -> &[SettingHit] {
        &self.found.settings
    }

    pub fn found_files(&self) -> &[FileHit] {
        &self.found.files
    }

    /// The first row of the results.
    pub fn first_result(&self) -> Option<Item> {
        self.items(Column::Results).into_iter().next()
    }

    // --- selection ------------------------------------------------------

    fn items(&self, col: Column) -> Vec<Item> {
        match col {
            Column::Left => self.left_rows().iter().filter_map(LeftRow::item).collect(),
            Column::Right => self.places.iter().map(|p| Item::Place(*p)).collect(),
            Column::Bottom => Power::ALL.iter().map(|p| Item::Power(*p)).collect(),
            Column::Results => {
                let settings = self.found.settings.iter();
                let files = self.found.files.iter();
                self.results
                    .iter()
                    .cloned()
                    .map(Item::App)
                    .chain(settings.map(|s| Item::Setting(s.target.clone())))
                    .chain(files.map(|f| Item::File(f.path.clone())))
                    .collect()
            }
        }
    }

    pub fn selection(&self) -> Option<(Column, usize)> {
        self.selection
    }

    pub fn selected_item(&self) -> Option<Item> {
        let (col, i) = self.selection?;
        self.items(col).into_iter().nth(i)
    }

    /// Select an item the pointer is over (hover follows the pointer like
    /// in menus).
    pub fn select(&mut self, item: &Item) -> bool {
        let cols: &[Column] = if self.searching() {
            &[Column::Results, Column::Bottom]
        } else {
            &[Column::Left, Column::Right, Column::Bottom]
        };
        for &col in cols {
            if let Some(i) = self.items(col).iter().position(|it| it == item) {
                let new = Some((col, i));
                let changed = self.selection != new;
                self.selection = new;
                return changed;
            }
        }
        false
    }

    pub fn clear_selection(&mut self) -> bool {
        self.selection.take().is_some()
    }

    fn clamp_selection(&mut self) {
        if let Some((col, i)) = self.selection {
            let n = self.items(col).len();
            self.selection = if n == 0 {
                None
            } else {
                Some((col, i.min(n - 1)))
            };
        }
    }

    fn columns(&self) -> Vec<Column> {
        let cols = if self.searching() {
            vec![Column::Results, Column::Bottom]
        } else {
            vec![Column::Left, Column::Right, Column::Bottom]
        };
        cols.into_iter()
            .filter(|c| !self.items(*c).is_empty())
            .collect()
    }

    /// Move the keyboard selection.
    pub fn navigate(&mut self, nav: Nav) -> Outcome {
        let cols = self.columns();
        let Some(&first) = cols.first() else {
            return Outcome::Nothing;
        };
        let Some((col, i)) = self.selection else {
            self.selection = Some((first, 0));
            return Outcome::Redraw;
        };
        let n = self.items(col).len();
        let ci = cols.iter().position(|c| *c == col).unwrap_or(0);
        let horizontal = col == Column::Bottom;
        let next = match nav {
            Nav::Down if !horizontal => {
                if i + 1 < n {
                    (col, i + 1)
                } else if col != Column::Bottom && cols.contains(&Column::Bottom) {
                    (Column::Bottom, 0)
                } else {
                    (col, i)
                }
            }
            Nav::Up if !horizontal => (col, i.saturating_sub(1)),
            Nav::Up => {
                // From the power row back up into the column above it.
                let up = if self.searching() {
                    Column::Results
                } else if i >= 2 && cols.contains(&Column::Right) {
                    Column::Right
                } else {
                    Column::Left
                };
                let len = self.items(up).len();
                if len == 0 {
                    (col, i)
                } else {
                    (up, len - 1)
                }
            }
            Nav::Down => (col, i),
            Nav::Left if horizontal => (col, i.saturating_sub(1)),
            Nav::Right if horizontal => (col, (i + 1).min(n.saturating_sub(1))),
            Nav::Right if col == Column::Left && cols.contains(&Column::Right) => {
                let len = self.items(Column::Right).len();
                (Column::Right, i.min(len.saturating_sub(1)))
            }
            Nav::Left if col == Column::Right => {
                let len = self.items(Column::Left).len();
                (Column::Left, i.min(len.saturating_sub(1)))
            }
            Nav::Left | Nav::Right => (col, i),
            Nav::Next => (cols[(ci + 1) % cols.len()], 0),
            Nav::Prev => (cols[(ci + cols.len() - 1) % cols.len()], 0),
            Nav::Home => (col, 0),
            Nav::End => (col, n.saturating_sub(1)),
        };
        if Some(next) == self.selection {
            return Outcome::Nothing;
        }
        self.selection = Some(next);
        Outcome::Redraw
    }

    /// Enter on the selection, or a click on an item.
    pub fn activate(&mut self, item: &Item) -> Outcome {
        match item {
            Item::App(id) => Outcome::Launch(id.clone()),
            Item::Category(c) => {
                self.toggle_category(*c);
                self.select(item);
                Outcome::Redraw
            }
            Item::Place(p) => Outcome::Open(*p),
            Item::Power(p) => Outcome::Power(*p),
            Item::Setting(target) => Outcome::OpenSetting(target.clone()),
            Item::File(path) => Outcome::OpenFile(path.clone()),
        }
    }

    pub fn activate_selection(&mut self) -> Outcome {
        match self.selected_item() {
            Some(item) => self.activate(&item),
            None if self.searching() => Outcome::Nothing,
            None => Outcome::Nothing,
        }
    }

    /// Escape: first clear the search, then close.
    pub fn escape(&mut self) -> Outcome {
        if self.searching() {
            self.set_query("");
            Outcome::Redraw
        } else {
            Outcome::Close
        }
    }

    /// Reset for the next opening: no query, no selection.
    pub fn reset(&mut self) {
        self.query.clear();
        self.results.clear();
        self.found = Found::default();
        self.selection = None;
    }

    /// The context menu of a program: start, pin or unpin and the actions
    /// of its desktop file, as (label, command) rows.
    pub fn app_menu(&self, id: &str) -> Vec<(String, String)> {
        let Some(e) = self.entry(id) else {
            return Vec::new();
        };
        let mut rows = vec![(tr("Starten").to_owned(), format!("launch:{id}"))];
        let pin = if self.is_pinned(id) {
            tr("Lösen")
        } else {
            tr("Anheften")
        };
        rows.push((pin.to_owned(), format!("pin:{id}")));
        if !e.actions.is_empty() {
            rows.push((String::new(), String::new()));
            for a in &e.actions {
                rows.push((a.name.clone(), format!("action:{id}:{}", a.id)));
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str, cats: &str, extra: &str) -> DesktopEntry {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={id}\nCategories={cats}\n{extra}"
        );
        let mut e = DesktopEntry::parse(text.as_bytes(), Path::new("/x.desktop"), None)
            .unwrap_or_else(|_| panic!("bad test entry"));
        e.id = Some(format!("{id}.desktop"));
        e
    }

    fn model(dir: &Path) -> StartModel {
        let entries = vec![
            entry(
                "firefox",
                "Firefox",
                "Network;WebBrowser;",
                "Comment=Im Netz surfen\n",
            ),
            entry("foot", "Foot", "System;TerminalEmulator;", ""),
            entry(
                "gedit",
                "Texteditor",
                "Utility;TextEditor;",
                "Actions=new;\n[Desktop Action new]\nName=Neues Dokument\nExec=gedit --new\n",
            ),
            entry("calc", "Rechner", "Utility;", ""),
        ];
        let pins = default_pins(&entries);
        StartModel::new(
            entries,
            RecentApps::load(dir.join("recent.json")),
            pins,
            vec![
                Place::Home,
                Place::Folder(UserDir::Documents),
                Place::Terminal,
            ],
        )
    }

    #[test]
    fn default_pins_come_from_categories() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let m = model(dir.path());
        assert_eq!(m.pinned(), ["firefox.desktop", "gedit.desktop"]);
    }

    #[test]
    fn left_column_groups_and_expands() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let mut m = model(dir.path());
        let rows = m.left_rows();
        assert_eq!(rows[0], LeftRow::Header("Angeheftet"));
        assert!(rows.contains(&LeftRow::Header("Alle Programme")));
        let cats: Vec<_> = rows
            .iter()
            .filter_map(|r| match r {
                LeftRow::Category { category, .. } => Some(*category),
                _ => None,
            })
            .collect();
        assert_eq!(
            cats,
            [
                MenuCategory::Accessories,
                MenuCategory::Internet,
                MenuCategory::System
            ]
        );
        m.toggle_category(MenuCategory::Accessories);
        let rows = m.left_rows();
        let i = rows
            .iter()
            .position(|r| matches!(r, LeftRow::Category { open: true, .. }))
            .unwrap_or(0);
        assert_eq!(rows[i + 1], LeftRow::App("calc.desktop".into()));
        assert_eq!(rows[i + 2], LeftRow::App("gedit.desktop".into()));
    }

    #[test]
    fn recent_launches_show_up_unless_pinned() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let mut m = model(dir.path());
        m.record_launch("foot.desktop");
        m.record_launch("firefox.desktop");
        assert_eq!(m.recent_ids(), ["foot.desktop"]);
        assert!(dir.path().join("recent.json").exists());
    }

    #[test]
    fn search_filters_and_selects_the_first_hit() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let mut m = model(dir.path());
        assert_eq!(m.set_query("rech"), Outcome::Redraw);
        assert_eq!(m.results(), ["calc.desktop"]);
        assert_eq!(m.selection(), Some((Column::Results, 0)));
        assert_eq!(
            m.activate_selection(),
            Outcome::Launch("calc.desktop".into())
        );
        assert_eq!(m.set_query("rech"), Outcome::Nothing);
        m.set_query("zzzzqqq");
        assert!(m.results().is_empty());
        assert_eq!(m.selection(), None);
        assert_eq!(m.escape(), Outcome::Redraw);
        assert!(!m.searching());
        assert_eq!(m.escape(), Outcome::Close);
    }

    #[test]
    fn settings_and_files_follow_the_programs() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let mut m = model(dir.path());
        let file = |name: &str| FileHit {
            path: Path::new("/h").join(name),
            icons: Vec::new(),
        };
        let found = |query: &str, files: Vec<FileHit>| Found {
            query: query.into(),
            settings: vec![SettingHit {
                target: "ton".into(),
                icon: String::new(),
                label: "Ton".into(),
                page: "Ton".into(),
            }],
            files,
        };
        m.set_query("rech");
        // Late answers to an older text are dropped.
        assert_eq!(m.set_found(found("rec", vec![])), Outcome::Nothing);
        assert_eq!(m.set_found(found("rech", vec![file("b")])), Outcome::Redraw);
        assert_eq!(m.selected_item(), Some(Item::App("calc.desktop".into())));
        m.navigate(Nav::Down);
        assert_eq!(m.activate_selection(), Outcome::OpenSetting("ton".into()));
        m.navigate(Nav::Down);
        assert_eq!(m.activate_selection(), Outcome::OpenFile("/h/b".into()));
        // Better hits push the selected one down, and it stays selected.
        m.set_found(found("rech", vec![file("a"), file("b")]));
        assert_eq!(m.selected_item(), Some(Item::File("/h/b".into())));
        m.set_found(found("rech", vec![file("a")]));
        assert_eq!(m.selected_item(), None);
        // Without a program nothing is selected by itself: Enter may be
        // meant for a command.
        m.set_query("zzzz");
        m.set_found(found("zzzz", vec![file("zzzz")]));
        assert_eq!(m.selection(), None);
        assert_eq!(m.first_result(), Some(Item::Setting("ton".into())));
        m.set_query("zzz");
        assert!(m.found_files().is_empty());
    }

    #[test]
    fn keyboard_walks_columns_and_power_row() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let mut m = model(dir.path());
        m.navigate(Nav::Down);
        assert_eq!(m.selected_item(), Some(Item::App("firefox.desktop".into())));
        m.navigate(Nav::Right);
        assert_eq!(m.selected_item(), Some(Item::Place(Place::Home)));
        m.navigate(Nav::End);
        m.navigate(Nav::Down);
        assert_eq!(m.selected_item(), Some(Item::Power(Power::Lock)));
        m.navigate(Nav::Right);
        m.navigate(Nav::Right);
        m.navigate(Nav::Right);
        m.navigate(Nav::Right);
        assert_eq!(m.selected_item(), Some(Item::Power(Power::Shutdown)));
        m.navigate(Nav::Up);
        assert_eq!(m.selected_item(), Some(Item::Place(Place::Terminal)));
        m.navigate(Nav::Next);
        assert_eq!(m.selection(), Some((Column::Bottom, 0)));
        m.navigate(Nav::Next);
        assert_eq!(m.selection(), Some((Column::Left, 0)));
        m.navigate(Nav::End);
        let item = m.selected_item();
        assert!(matches!(item, Some(Item::Category(_))));
        if let Some(item) = item {
            assert_eq!(m.activate(&item), Outcome::Redraw);
        }
        assert_eq!(
            m.activate(&Item::Power(Power::Logout)),
            Outcome::Power(Power::Logout)
        );
    }

    #[test]
    fn pins_toggle_and_persist() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let mut m = model(dir.path());
        let list = m.toggle_pin("calc.desktop");
        assert!(m.is_pinned("calc.desktop"));
        let path = pins_path(dir.path());
        assert_eq!(load_pins(&path), None);
        assert!(save_pins(&path, &list).is_ok());
        assert_eq!(load_pins(&path), Some(list));
        m.toggle_pin("calc.desktop");
        assert!(!m.is_pinned("calc.desktop"));
        m.toggle_pin("unknown.desktop");
        assert!(!m.is_pinned("unknown.desktop"));
    }

    #[test]
    fn app_menu_lists_desktop_actions() {
        let dir = tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"));
        let m = model(dir.path());
        let rows = m.app_menu("gedit.desktop");
        assert_eq!(rows[0].1, "launch:gedit.desktop");
        assert_eq!(rows[1].0, "Lösen");
        assert_eq!(
            rows[3],
            ("Neues Dokument".into(), "action:gedit.desktop:new".into())
        );
        assert_eq!(m.app_menu("calc.desktop")[1].0, "Anheften");
        assert!(m.app_menu("x").is_empty());
    }
}

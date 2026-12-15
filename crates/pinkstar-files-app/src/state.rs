// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the file manager remembers between runs: window size, sidebar
//! width, view, sorting and column widths. Stored as TOML in the state
//! directory; anything broken or out of range falls back to defaults.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use pinkstar_files::listing::{SortKey, SortSpec};
use pinkstar_xdg::BaseDirs;
use serde::{Deserialize, Serialize};

/// 2 added the view per kind of folder.
const VERSION: u32 = 2;

/// Icon edge lengths of the zoom steps of the icon view.
pub const ICON_SIZES: [u32; 5] = [32, 48, 64, 96, 128];

/// Default widths of the name, size, type and date columns.
pub const COLUMNS: [f32; 4] = [280.0, 88.0, 160.0, 136.0];

/// Narrowest a column gets by dragging.
pub const COLUMN_MIN: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    Details,
    Icons,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    pub sidebar: f32,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 960.0,
            height: 640.0,
            sidebar: 200.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub mode: ViewMode,
    pub icon_size: u32,
    pub show_hidden: bool,
    pub sort: String,
    pub descending: bool,
    pub dirs_first: bool,
    pub columns: Vec<f32>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            mode: ViewMode::Details,
            icon_size: 64,
            show_hidden: false,
            sort: "name".to_owned(),
            descending: false,
            dirs_first: true,
            columns: COLUMNS.to_vec(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub window: WindowState,
    pub view: ViewState,
    /// View chosen for a kind of folder ("pictures", "trash", ...), so
    /// pictures open as icons once that was picked there.
    pub modes: BTreeMap<String, ViewMode>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: VERSION,
            window: WindowState::default(),
            view: ViewState::default(),
            modes: BTreeMap::new(),
        }
    }
}

pub fn sort_name(key: SortKey) -> &'static str {
    match key {
        SortKey::Name => "name",
        SortKey::Size => "size",
        SortKey::Modified => "modified",
        SortKey::Type => "type",
    }
}

fn sort_key(name: &str) -> Option<SortKey> {
    Some(match name {
        "name" => SortKey::Name,
        "size" => SortKey::Size,
        "modified" => SortKey::Modified,
        "type" => SortKey::Type,
        _ => return None,
    })
}

impl State {
    /// `files.toml` in the state directory of the desktop.
    pub fn default_path(base: &BaseDirs) -> PathBuf {
        base.pinkstar_state_dir().join("files.toml")
    }

    pub fn parse(text: &str) -> Self {
        let mut s: State = toml::from_str(text).unwrap_or_default();
        s.repair();
        s
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| State::default(), |t| State::parse(&t))
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        pinkstar_settings::atomic::write_atomic(path, self.to_toml().as_bytes())
    }

    pub fn sort(&self) -> SortSpec {
        SortSpec {
            key: sort_key(&self.view.sort).unwrap_or(SortKey::Name),
            descending: self.view.descending,
            dirs_first: self.view.dirs_first,
        }
    }

    /// The view for a kind of folder: what was picked there last, else
    /// the general one.
    pub fn mode_for(&self, kind: &str) -> ViewMode {
        self.modes.get(kind).copied().unwrap_or(self.view.mode)
    }

    pub fn set_mode_for(&mut self, kind: &str, mode: ViewMode) {
        self.modes.insert(kind.to_owned(), mode);
        self.view.mode = mode;
    }

    pub fn set_sort(&mut self, spec: SortSpec) {
        self.view.sort = sort_name(spec.key).to_owned();
        self.view.descending = spec.descending;
        self.view.dirs_first = spec.dirs_first;
    }

    /// Pull everything into a usable range, so a hand-edited or old file
    /// cannot produce a window too small to use.
    fn repair(&mut self) {
        let d = State::default();
        let fix = |v: f32, min: f32, max: f32, default: f32| {
            if v.is_finite() {
                v.clamp(min, max).round()
            } else {
                default
            }
        };
        let w = &mut self.window;
        w.width = fix(w.width, 480.0, 8000.0, d.window.width);
        w.height = fix(w.height, 320.0, 8000.0, d.window.height);
        w.sidebar = fix(w.sidebar, 120.0, 480.0, d.window.sidebar);
        let v = &mut self.view;
        if !ICON_SIZES.contains(&v.icon_size) {
            v.icon_size = ICON_SIZES
                .iter()
                .copied()
                .min_by_key(|s| s.abs_diff(v.icon_size))
                .unwrap_or(64);
        }
        if sort_key(&v.sort).is_none() {
            v.sort = d.view.sort.clone();
        }
        if v.columns.len() != COLUMNS.len() {
            v.columns = COLUMNS.to_vec();
        }
        for (c, default) in v.columns.iter_mut().zip(COLUMNS) {
            *c = fix(*c, COLUMN_MIN, 1600.0, default);
        }
        self.version = VERSION;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let mut s = State::default();
        s.window.width = 1200.0;
        s.view.mode = ViewMode::Icons;
        s.view.icon_size = 96;
        s.set_sort(SortSpec {
            key: SortKey::Modified,
            descending: true,
            dirs_first: false,
        });
        let back = State::parse(&s.to_toml());
        assert_eq!(back, s);
        assert_eq!(back.sort().key, SortKey::Modified);
    }

    #[test]
    fn remembers_the_view_per_kind_and_reads_version_one() {
        let mut s = State::default();
        s.set_mode_for("pictures", ViewMode::Icons);
        assert_eq!(s.mode_for("pictures"), ViewMode::Icons);
        s.set_mode_for("default", ViewMode::Details);
        assert_eq!(s.mode_for("pictures"), ViewMode::Icons);
        assert_eq!(s.mode_for("music"), ViewMode::Details);
        let back = State::parse(&s.to_toml());
        assert_eq!(back, s);
        // A file of version 1 has no kinds; it still loads.
        let old = State::parse("version = 1\n[view]\nmode = \"icons\"\n");
        assert_eq!(old.version, VERSION);
        assert_eq!(old.mode_for("pictures"), ViewMode::Icons);
    }

    #[test]
    fn repairs_broken_values() {
        let s = State::parse(
            "[window]\nwidth = 10\nheight = 99999\nsidebar = nan\n\
             [view]\nicon_size = 70\nsort = \"farbe\"\ncolumns = [1, 2]\nmode = \"icons\"\n",
        );
        assert_eq!(s.window.width, 480.0);
        assert_eq!(s.window.height, 8000.0);
        assert_eq!(s.window.sidebar, 200.0);
        assert_eq!(s.view.icon_size, 64);
        assert_eq!(s.view.sort, "name");
        assert_eq!(s.view.columns, COLUMNS.to_vec());
        assert_eq!(s.view.mode, ViewMode::Icons);
    }

    #[test]
    fn garbage_gives_defaults_and_saving_works() {
        assert_eq!(State::parse("das ist kein toml ["), State::default());
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("sub/files.toml");
        let mut s = State::default();
        s.view.show_hidden = true;
        s.save(&path).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(State::load(&path), s);
        assert_eq!(
            State::load(&dir.path().join("fehlt.toml")),
            State::default()
        );
    }
}

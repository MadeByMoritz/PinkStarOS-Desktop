// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The sidebar rows and what they do: places, bookmarks and drives,
//! mounting, ejecting, and following UDisks2 as drives come and go.

use crate::text;
use std::path::{Path, PathBuf};

use orbit_files::drives::{Drives, Medium, Volume};
use orbit_files::places::Bookmarks;
use orbit_files::places::{standard_places, volume_places, PlaceKind};
use orbit_kit::geom::Point;
use orbit_kit::wayland::Runtime;
use orbit_kit::widgets::Menu;
use orbit_kit::Placement;
use orbit_xdg::{BaseDirs, UserDirs};

use super::{Ctx, Files, SideTarget};
use crate::entry::Interner;
use crate::location::Location;
use crate::text::errors;
use crate::text::format;
use crate::ui::menus::{side_menu, SideKind};
use crate::ui::sidebar::{Section, SideItem, Sidebar};

/// Drives shown with `--mock-drives`: a mounted stick with a folder of
/// its own and an unmounted card.
fn mock_volumes(mounted: Option<PathBuf>) -> Vec<Volume> {
    let stick = Volume {
        object_path: "/mock/stick".into(),
        device: PathBuf::from("/dev/sdx1"),
        name: text::mock_stick().into(),
        label: text::mock_stick().into(),
        uuid: String::new(),
        fs_type: "vfat".into(),
        size: 16_000_000_000,
        used: Some(11_200_000_000),
        available: Some(4_800_000_000),
        mount_points: mounted.into_iter().collect(),
        removable: true,
        ejectable: true,
        system: false,
        auto: true,
        usb: true,
        read_only: false,
        medium: Medium::Disk,
        icon_name: "drive-removable-media".into(),
        drive: Some("/mock/drive".into()),
    };
    let card = Volume {
        object_path: "/mock/card".into(),
        device: PathBuf::from("/dev/mmcblk0p1"),
        name: text::mock_card().into(),
        label: String::new(),
        uuid: String::new(),
        fs_type: "exfat".into(),
        size: 64_000_000_000,
        used: None,
        available: None,
        mount_points: Vec::new(),
        removable: true,
        ejectable: true,
        system: false,
        auto: true,
        usb: true,
        read_only: false,
        medium: Medium::Card,
        icon_name: "media-flash".into(),
        drive: Some("/mock/card-drive".into()),
    };
    vec![stick, card]
}

/// What the rows of a sidebar are made from.
pub struct SideSource<'a> {
    pub base: &'a BaseDirs,
    pub user_dirs: &'a UserDirs,
    pub bookmarks: &'a Bookmarks,
    pub volumes: &'a [Volume],
    /// `None` leaves the trash out.
    pub trash_icon: Option<&'a str>,
}

/// Rows and their targets, in sidebar order.
pub fn side_rows(src: &SideSource<'_>) -> Vec<(SideItem, SideTarget)> {
    let mut rows = Vec::new();
    let item = |section, label: &str, icon: &str| SideItem {
        section,
        label: label.to_owned(),
        icon: icon.to_owned(),
        usage: None,
        eject: false,
        dim: false,
        drop: true,
        tooltip: None,
    };
    for p in standard_places(src.base, src.user_dirs) {
        let (label, loc) = match (&p.kind, &p.path) {
            (PlaceKind::Home, Some(path)) => (text::home().to_owned(), Location::Dir(path.clone())),
            (PlaceKind::Trash, _) => (text::trash().to_owned(), Location::Trash),
            (PlaceKind::Root, Some(path)) => {
                (text::filesystem().to_owned(), Location::Dir(path.clone()))
            }
            (_, Some(path)) => (p.name.clone(), Location::Dir(path.clone())),
            (_, None) => continue,
        };
        let icon = match (loc.is_trash(), src.trash_icon) {
            (false, _) => p.icon_name.clone(),
            (true, Some(icon)) => icon.to_owned(),
            (true, None) => continue,
        };
        rows.push((item(Section::Places, &label, &icon), SideTarget::Place(loc)));
    }
    for b in src.bookmarks.items() {
        let Some(path) = b.path() else {
            continue;
        };
        // What is on a drive comes and goes with it.
        if !path.exists() && on_drive(&path) {
            continue;
        }
        // Any other bookmark whose target is missing stays, shown less
        // bright.
        let icon = if path.is_file() {
            "text-x-generic"
        } else {
            "folder"
        };
        let mut it = item(Section::Bookmarks, &b.display_name(), icon);
        it.dim = !path.exists();
        it.drop = path.is_dir();
        it.tooltip = Some(path.display().to_string());
        rows.push((
            it,
            SideTarget::Bookmark {
                uri: b.uri.clone(),
                location: Location::Dir(path),
            },
        ));
    }
    let places = volume_places(src.volumes);
    for p in places {
        let PlaceKind::Volume {
            object_path,
            ejectable,
        } = &p.kind
        else {
            continue;
        };
        let Some(v) = src.volumes.iter().find(|v| &v.object_path == object_path) else {
            continue;
        };
        let mut it = item(Section::Drives, &p.name, &p.icon_name);
        it.eject = *ejectable || v.is_mounted();
        it.dim = !v.is_mounted();
        it.drop = v.is_mounted();
        it.usage = match (v.used, v.is_mounted()) {
            (Some(u), true) if v.size > 0 => Some(u as f32 / v.size as f32),
            _ => None,
        };
        it.tooltip = Some(format!("{} · {}", format::size(v.size), v.fs_type));
        rows.push((it, SideTarget::Drive(Box::new(v.clone()))));
    }
    rows
}

/// Whether a path lies where drives that are plugged in are mounted.
fn on_drive(path: &Path) -> bool {
    let short = path
        .strip_prefix("/")
        .ok()
        .and_then(|p| p.components().next())
        .and_then(|c| c.as_os_str().to_str())
        .and_then(|name| name.strip_prefix("usb"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    short || path.starts_with("/media") || path.starts_with("/run/media")
}

/// The folder behind a row; drives have one once they are mounted.
pub fn side_location(t: &SideTarget) -> Option<Location> {
    match t {
        SideTarget::Place(l) | SideTarget::Bookmark { location: l, .. } => Some(l.clone()),
        SideTarget::Drive(v) => v.mount_points.first().cloned().map(Location::Dir),
    }
}

/// The row that stands for `loc`: the deepest one that holds it, so a
/// folder inside the pictures marks the pictures.
pub fn side_mark(rows: &[SideTarget], loc: &Location) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (i, t) in rows.iter().enumerate() {
        let Some(l) = side_location(t) else {
            continue;
        };
        let depth = match (&l, loc) {
            (Location::Trash, Location::Trash) => 1,
            (Location::Dir(a), Location::Dir(b)) if b.starts_with(a) => a.components().count(),
            _ => continue,
        };
        if best.is_none_or(|(_, d)| depth > d) {
            best = Some((i, depth));
        }
    }
    best.map(|b| b.0)
}

impl Files {
    fn side_rows(&self) -> Vec<(SideItem, SideTarget)> {
        side_rows(&SideSource {
            base: &self.base,
            user_dirs: &self.user_dirs,
            bookmarks: &self.bookmarks,
            volumes: &self.volumes,
            trash_icon: Some(self.location_icon(&Location::Trash)),
        })
    }

    pub(crate) fn refresh_sidebar(&mut self, rt: &mut Runtime, wi: usize) {
        let rows = self.side_rows();
        let (items, targets): (Vec<SideItem>, Vec<SideTarget>) = rows.into_iter().unzip();
        let Some(w) = self.wins.get_mut(wi) else {
            return;
        };
        w.side = targets;
        let id = w.ids.sidebar;
        if let Some(app) = rt.ui(w.win) {
            app.with_widget::<Sidebar, _>(id, |s, cx| s.set_items(cx, items, None));
        }
        self.mark_sidebar(rt, wi);
    }

    /// Mark the row of the current location.
    pub(crate) fn mark_sidebar(&mut self, rt: &mut Runtime, wi: usize) {
        let Some(w) = self.wins.get(wi) else {
            return;
        };
        let mark = side_mark(&w.side, &w.tabs.current().location);
        let id = w.ids.sidebar;
        if let Some(app) = rt.ui(w.win) {
            app.with_widget::<Sidebar, _>(id, |s, cx| {
                let items = s.items().to_vec();
                s.set_items(cx, items, mark);
            });
        }
    }

    /// A row was clicked or chosen with the keyboard.
    pub(crate) fn side_activate(&mut self, rt: &mut Runtime, wi: usize, i: usize, tab: bool) {
        let Some(t) = self.wins[wi].side.get(i).cloned() else {
            return;
        };
        if let SideTarget::Drive(v) = &t {
            if !v.is_mounted() {
                self.mount(rt, wi, (**v).clone(), tab);
                return;
            }
        }
        let Some(loc) = side_location(&t) else {
            return;
        };
        if let Location::Dir(p) = &loc {
            if p.is_file() {
                let mime = self
                    .sources
                    .read(p, &mut Interner::default())
                    .map(|e| e.mime.to_string())
                    .unwrap_or_default();
                self.open_files(rt, vec![(p.clone(), mime)]);
                return;
            }
            if !p.is_dir() {
                self.message(
                    rt,
                    "dialog-error",
                    text::err_folder_gone(),
                    &text::gone(p.display()),
                );
                return;
            }
        }
        if tab {
            self.open_tab(rt, wi, loc, false);
        } else {
            self.navigate(rt, wi, loc);
            let id = self.wins[wi].ids.view;
            if let Some(app) = rt.ui(self.wins[wi].win) {
                app.set_focus(Some(id));
            }
        }
    }

    pub(crate) fn side_context(
        &mut self,
        rt: &mut Runtime,
        wi: usize,
        pos: Point,
        row: Option<usize>,
    ) {
        let Some(i) = row else {
            return;
        };
        let Some(t) = self.wins[wi].side.get(i) else {
            return;
        };
        let kind = match t {
            SideTarget::Place(Location::Trash) => SideKind::Trash,
            SideTarget::Place(_) => SideKind::Place,
            SideTarget::Bookmark { .. } => SideKind::Bookmark,
            SideTarget::Drive(v) => SideKind::Drive {
                mounted: v.is_mounted(),
                ejectable: v.ejectable,
            },
        };
        let items = side_menu(kind, self.trash_full);
        self.wins[wi].ctx = Some(Ctx::Side(i));
        if let Some(app) = rt.ui(self.wins[wi].win) {
            app.open_popup(Menu::new(items), Placement::At(pos));
        }
    }

    /// Commands of the sidebar context menu.
    pub(crate) fn side_command(&mut self, rt: &mut Runtime, wi: usize, i: usize, cmd: &str) {
        let Some(t) = self.wins[wi].side.get(i).cloned() else {
            return;
        };
        match cmd {
            "side-open" => self.side_activate(rt, wi, i, false),
            "side-open-tab" => self.side_activate(rt, wi, i, true),
            "side-properties" => {
                if let Some(Location::Dir(p)) = side_location(&t) {
                    self.open_properties(rt, vec![p]);
                }
            }
            "side-rename" => {
                if let SideTarget::Bookmark { uri, .. } = &t {
                    let label = self
                        .bookmarks
                        .items()
                        .iter()
                        .find(|b| &b.uri == uri)
                        .map(|b| b.display_name())
                        .unwrap_or_default();
                    self.ask_bookmark_name(rt, uri.clone(), &label);
                }
            }
            "side-remove" => {
                if let SideTarget::Bookmark { uri, .. } = &t {
                    self.bookmarks.remove(uri);
                    self.save_bookmarks(rt);
                }
            }
            "side-mount" => {
                if let SideTarget::Drive(v) = t {
                    self.mount(rt, wi, *v, false);
                }
            }
            "side-unmount" | "side-eject" => {
                if let SideTarget::Drive(v) = t {
                    self.unmount(rt, *v, cmd == "side-eject");
                }
            }
            _ => {}
        }
    }

    pub(crate) fn save_bookmarks(&mut self, rt: &mut Runtime) {
        if let Err(e) = self.bookmarks.save() {
            self.message(
                rt,
                "dialog-error",
                text::err_bookmarks(),
                &errors::io_text(&e),
            );
        }
        for wi in 0..self.wins.len() {
            self.refresh_sidebar(rt, wi);
            self.wins[wi].menus = None;
            self.update_menus(rt, wi);
        }
    }

    pub(crate) fn add_bookmarks(&mut self, rt: &mut Runtime, paths: &[PathBuf]) {
        let mut added = false;
        for p in paths.iter().filter(|p| p.exists()) {
            added |= self.bookmarks.add_path(p, None);
        }
        if added {
            self.save_bookmarks(rt);
        }
    }

    pub(crate) fn remove_bookmarks(&mut self, rt: &mut Runtime, paths: &[PathBuf]) {
        let uris: Vec<String> = self
            .bookmarks
            .items()
            .iter()
            .filter(|b| b.path().is_some_and(|p| paths.contains(&p)))
            .map(|b| b.uri.clone())
            .collect();
        for uri in &uris {
            self.bookmarks.remove(uri);
        }
        if !uris.is_empty() {
            self.save_bookmarks(rt);
        }
    }

    pub(crate) fn is_bookmarked(&self, path: &Path) -> bool {
        self.bookmarks
            .items()
            .iter()
            .any(|b| b.path().as_deref() == Some(path))
    }

    // --- drives ------------------------------------------------------------

    pub(crate) fn install_drives(&mut self, rt: &mut Runtime) {
        if self.mock_drives {
            let dir = std::env::temp_dir().join("orbit-files-mock-stick");
            let _ = std::fs::create_dir_all(dir.join(text::mock_folder()));
            let _ = std::fs::write(dir.join(text::mock_readme()), text::mock_readme_text());
            self.volumes = mock_volumes(Some(dir));
            self.receivers = vec![orbit_obex::devices::Device {
                address: "00:00:00:00:00:00".into(),
                name: text::mock_phone().into(),
                icon: Some("phone".into()),
            }];
            for wi in 0..self.wins.len() {
                self.refresh_sidebar(rt, wi);
            }
            return;
        }
        self.look_for_receivers(rt);
        // The system bus may take a moment; the window does not wait.
        let spawned = rt.spawn(
            || {
                let d = Drives::connect()?;
                let v = d.volumes()?;
                let events = d.watch().ok();
                Ok::<_, orbit_files::drives::DrivesError>((d, v, events))
            },
            move |rt, r| match r {
                Ok((d, v, events)) => {
                    super::with_current(|f| {
                        f.drives = Some(d);
                        f.set_volumes(rt, v);
                    });
                    if let Some(events) = events {
                        follow_drives(rt, events);
                    }
                }
                Err(e) => tracing::info!("drives not available: {}", errors::drives_text(&e)),
            },
        );
        if let Err(e) = spawned {
            tracing::warn!("drives not read: {e}");
        }
    }

    fn set_volumes(&mut self, rt: &mut Runtime, volumes: Vec<Volume>) {
        if volumes == self.volumes {
            return;
        }
        // Tabs on a drive that was pulled out go home, without a word.
        let gone: Vec<PathBuf> = self
            .volumes
            .iter()
            .flat_map(|v| &v.mount_points)
            .filter(|m| !volumes.iter().any(|v| v.mount_points.contains(m)))
            .cloned()
            .collect();
        self.volumes = volumes;
        self.leave(rt, &gone);
        for wi in 0..self.wins.len() {
            self.refresh_sidebar(rt, wi);
        }
    }

    /// Shows the home folder in windows that are in one of these folders.
    fn leave(&mut self, rt: &mut Runtime, folders: &[PathBuf]) {
        for wi in 0..self.wins.len() {
            let inside = self.wins[wi]
                .tabs
                .current()
                .location
                .dir()
                .is_some_and(|d| folders.iter().any(|m| d.starts_with(m)));
            if inside {
                let home = self.home.clone();
                self.navigate(rt, wi, Location::Dir(home));
            }
        }
    }

    pub(crate) fn reread_volumes(&mut self, rt: &mut Runtime) {
        let Some(d) = self.drives.clone() else {
            return;
        };
        let _ = rt.spawn(
            move || d.volumes(),
            move |rt, r| {
                if let Ok(v) = r {
                    super::with_current(|f| f.set_volumes(rt, v));
                }
            },
        );
    }

    fn mount(&mut self, rt: &mut Runtime, wi: usize, v: Volume, tab: bool) {
        let win = self.wins[wi].win;
        if self.mock_drives {
            let dir = std::env::temp_dir().join("orbit-files-mock-card");
            let _ = std::fs::create_dir_all(&dir);
            if let Some(m) = self
                .volumes
                .iter_mut()
                .find(|m| m.object_path == v.object_path)
            {
                m.mount_points = vec![dir.clone()];
                m.used = Some(m.size / 4);
            }
            self.after_mount(rt, win, Ok(dir), tab);
            return;
        }
        let Some(d) = self.drives.clone() else {
            return;
        };
        let _ = rt.spawn(
            move || d.mount(&v),
            move |rt, r| {
                super::with_current(|f| {
                    f.after_mount(rt, win, r.map_err(|e| errors::drives_text(&e)), tab);
                });
            },
        );
    }

    fn after_mount(
        &mut self,
        rt: &mut Runtime,
        win: orbit_kit::wayland::Window,
        r: Result<PathBuf, String>,
        tab: bool,
    ) {
        match r {
            Ok(path) => {
                self.reread_volumes(rt);
                for wi in 0..self.wins.len() {
                    self.refresh_sidebar(rt, wi);
                }
                if let Some(wi) = self.win_index(win) {
                    if tab {
                        self.open_tab(rt, wi, Location::Dir(path), false);
                    } else {
                        self.navigate(rt, wi, Location::Dir(path));
                    }
                }
            }
            Err(text) => self.message(rt, "dialog-error", text::err_mount(), &text),
        }
    }

    fn unmount(&mut self, rt: &mut Runtime, v: Volume, eject: bool) {
        // Tabs on the drive move away first, so nothing holds it busy.
        let mounts = v.mount_points.clone();
        self.leave(rt, &mounts);
        if self.mock_drives {
            if let Some(m) = self
                .volumes
                .iter_mut()
                .find(|m| m.object_path == v.object_path)
            {
                m.mount_points.clear();
                m.used = None;
            }
            if eject {
                self.volumes.retain(|m| m.object_path != v.object_path);
            }
            for wi in 0..self.wins.len() {
                self.refresh_sidebar(rt, wi);
            }
            return;
        }
        let Some(d) = self.drives.clone() else {
            return;
        };
        let _ = rt.spawn(
            move || {
                if eject {
                    d.eject(&v)
                } else {
                    d.unmount(&v)
                }
            },
            move |rt, r| {
                super::with_current(|f| match r {
                    Ok(()) => f.reread_volumes(rt),
                    Err(e) => f.message(
                        rt,
                        "dialog-error",
                        if eject {
                            text::err_eject()
                        } else {
                            text::err_unmount()
                        },
                        &errors::drives_text(&e),
                    ),
                });
            },
        );
    }

    /// The location a dropped-on sidebar row stands for.
    pub(crate) fn side_drop_target(&self, wi: usize, i: usize) -> Option<Location> {
        self.wins[wi].side.get(i).and_then(side_location)
    }
}

/// Forward UDisks2 signals to the loop; each one rereads the volumes.
fn follow_drives(
    rt: &mut Runtime,
    events: std::sync::mpsc::Receiver<orbit_files::drives::DriveEvent>,
) {
    let tx = match rt.channel(move |rt, ()| super::with_current(|f| f.reread_volumes(rt))) {
        Ok(tx) => tx,
        Err(e) => {
            tracing::warn!("drive changes not followed: {e}");
            return;
        }
    };
    let spawned = std::thread::Builder::new()
        .name("orbit-files-drives".into())
        .spawn(move || {
            while events.recv().is_ok() {
                if !tx.send(()) {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("drive changes not followed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_on_drives_are_known_by_their_place() {
        for p in ["/media/u/STICK/a", "/run/media/u/X", "/usb1", "/usb12/b"] {
            assert!(on_drive(Path::new(p)), "{p}");
        }
        for p in ["/home/u/usb1", "/usb", "/usbx", "/usr", "/srv"] {
            assert!(!on_drive(Path::new(p)), "{p}");
        }
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The sidebar rows and what they do: places, bookmarks and drives,
//! mounting, ejecting, and following UDisks2 as drives come and go.

use std::path::PathBuf;

use pinkstar_files::drives::{Drives, Volume};
use pinkstar_files::places::{standard_places, volume_places, PlaceKind};
use pinkstar_kit::geom::Point;
use pinkstar_kit::wayland::Runtime;
use pinkstar_kit::widgets::Menu;
use pinkstar_kit::Placement;

use super::{Ctx, Files, SideTarget};
use crate::errors;
use crate::format;
use crate::location::Location;
use crate::ui::menus::{side_menu, SideKind};
use crate::ui::sidebar::{Section, SideItem, Sidebar};

/// Drives shown with `--mock-drives`: a mounted stick with a folder of
/// its own and an unmounted card.
fn mock_volumes(mounted: Option<PathBuf>) -> Vec<Volume> {
    let stick = Volume {
        object_path: "/mock/stick".into(),
        device: PathBuf::from("/dev/sdx1"),
        name: "USB-Stick".into(),
        label: "USB-Stick".into(),
        uuid: String::new(),
        fs_type: "vfat".into(),
        size: 16_000_000_000,
        used: Some(11_200_000_000),
        available: Some(4_800_000_000),
        mount_points: mounted.into_iter().collect(),
        removable: true,
        ejectable: true,
        system: false,
        read_only: false,
        icon_name: "drive-removable-media".into(),
        drive: Some("/mock/drive".into()),
    };
    let card = Volume {
        object_path: "/mock/card".into(),
        device: PathBuf::from("/dev/mmcblk0p1"),
        name: "Speicherkarte".into(),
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
        read_only: false,
        icon_name: "media-flash".into(),
        drive: Some("/mock/card-drive".into()),
    };
    vec![stick, card]
}

impl Files {
    /// Rows and their targets, in sidebar order.
    fn side_rows(&self) -> Vec<(SideItem, SideTarget)> {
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
        for p in standard_places(&self.base, &self.user_dirs) {
            let (label, loc) = match (&p.kind, &p.path) {
                (PlaceKind::Home, Some(path)) => (
                    "Persönlicher Ordner".to_owned(),
                    Location::Dir(path.clone()),
                ),
                (PlaceKind::Trash, _) => ("Papierkorb".to_owned(), Location::Trash),
                (PlaceKind::Root, Some(path)) => {
                    ("Dateisystem".to_owned(), Location::Dir(path.clone()))
                }
                (_, Some(path)) => (p.name.clone(), Location::Dir(path.clone())),
                (_, None) => continue,
            };
            let icon = if loc.is_trash() {
                self.location_icon(&loc).to_owned()
            } else {
                p.icon_name.clone()
            };
            rows.push((item(Section::Places, &label, &icon), SideTarget::Place(loc)));
        }
        for b in self.bookmarks.items() {
            let Some(path) = b.path() else {
                continue;
            };
            let mut it = item(Section::Bookmarks, &b.display_name(), "folder");
            it.dim = !path.is_dir();
            it.tooltip = Some(path.display().to_string());
            rows.push((
                it,
                SideTarget::Bookmark {
                    uri: b.uri.clone(),
                    location: Location::Dir(path),
                },
            ));
        }
        let places = volume_places(&self.volumes);
        for p in places {
            let PlaceKind::Volume {
                object_path,
                ejectable,
            } = &p.kind
            else {
                continue;
            };
            let Some(v) = self.volumes.iter().find(|v| &v.object_path == object_path) else {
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

    fn side_location(t: &SideTarget) -> Option<Location> {
        match t {
            SideTarget::Place(l) | SideTarget::Bookmark { location: l, .. } => Some(l.clone()),
            SideTarget::Drive(v) => v.mount_points.first().cloned().map(Location::Dir),
        }
    }

    /// Mark the row of the current location: the deepest one that holds
    /// it, so a folder inside the pictures marks the pictures.
    pub(crate) fn mark_sidebar(&mut self, rt: &mut Runtime, wi: usize) {
        let Some(w) = self.wins.get(wi) else {
            return;
        };
        let loc = &w.tabs.current().location;
        let mut best: Option<(usize, usize)> = None;
        for (i, t) in w.side.iter().enumerate() {
            let Some(l) = Self::side_location(t) else {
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
        let id = w.ids.sidebar;
        if let Some(app) = rt.ui(w.win) {
            app.with_widget::<Sidebar, _>(id, |s, cx| {
                let items = s.items().to_vec();
                s.set_items(cx, items, best.map(|b| b.0));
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
        let Some(loc) = Self::side_location(&t) else {
            return;
        };
        if let Location::Dir(p) = &loc {
            if !p.is_dir() {
                self.message(
                    rt,
                    "dialog-error",
                    "Der Ordner ist nicht da.",
                    &format!("„{}“ gibt es nicht mehr.", p.display()),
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
                if let Some(Location::Dir(p)) = Self::side_location(&t) {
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
                "Die Lesezeichen ließen sich nicht speichern.",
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
        for p in paths.iter().filter(|p| p.is_dir()) {
            added |= self.bookmarks.add_path(p, None);
        }
        if added {
            self.save_bookmarks(rt);
        }
    }

    // --- drives ------------------------------------------------------------

    pub(crate) fn install_drives(&mut self, rt: &mut Runtime) {
        if self.mock_drives {
            let dir = std::env::temp_dir().join("pinkstar-files-mock-stick");
            let _ = std::fs::create_dir_all(dir.join("Fotos"));
            let _ = std::fs::write(dir.join("Liesmich.txt"), "Ein erfundener USB-Stick.\n");
            self.volumes = mock_volumes(Some(dir));
            for wi in 0..self.wins.len() {
                self.refresh_sidebar(rt, wi);
            }
            return;
        }
        // The system bus may take a moment; the window does not wait.
        let spawned = rt.spawn(
            || {
                let d = Drives::connect()?;
                let v = d.volumes()?;
                let events = d.watch().ok();
                Ok::<_, pinkstar_files::drives::DrivesError>((d, v, events))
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
        self.volumes = volumes;
        for wi in 0..self.wins.len() {
            self.refresh_sidebar(rt, wi);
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
            let dir = std::env::temp_dir().join("pinkstar-files-mock-card");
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
        win: pinkstar_kit::wayland::Window,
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
            Err(text) => self.message(
                rt,
                "dialog-error",
                "Das Laufwerk ließ sich nicht einhängen.",
                &text,
            ),
        }
    }

    fn unmount(&mut self, rt: &mut Runtime, v: Volume, eject: bool) {
        // Tabs on the drive move away first, so nothing holds it busy.
        let mounts = v.mount_points.clone();
        for wi in 0..self.wins.len() {
            let on = |l: &Location| {
                l.dir()
                    .is_some_and(|d| mounts.iter().any(|m| d.starts_with(m)))
            };
            if on(&self.wins[wi].tabs.current().location) {
                let home = self.home.clone();
                self.navigate(rt, wi, Location::Dir(home));
            }
        }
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
                            "Das Laufwerk ließ sich nicht auswerfen."
                        } else {
                            "Das Laufwerk ließ sich nicht aushängen."
                        },
                        &errors::drives_text(&e),
                    ),
                });
            },
        );
    }

    /// The location a dropped-on sidebar row stands for.
    pub(crate) fn side_drop_target(&self, wi: usize, i: usize) -> Option<Location> {
        self.wins[wi].side.get(i).and_then(Self::side_location)
    }
}

/// Forward UDisks2 signals to the loop; each one rereads the volumes.
fn follow_drives(
    rt: &mut Runtime,
    events: std::sync::mpsc::Receiver<pinkstar_files::drives::DriveEvent>,
) {
    let tx = match rt.channel(move |rt, ()| super::with_current(|f| f.reread_volumes(rt))) {
        Ok(tx) => tx,
        Err(e) => {
            tracing::warn!("drive changes not followed: {e}");
            return;
        }
    };
    let spawned = std::thread::Builder::new()
        .name("pinkstar-files-drives".into())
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

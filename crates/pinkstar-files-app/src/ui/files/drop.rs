// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Files dropped on the view, a folder in it, a tab, a breadcrumb or the
//! sidebar: moved by default, copied with Ctrl, trashed on the trash.

use std::path::PathBuf;

use pinkstar_kit::event::Modifiers;
use pinkstar_kit::wayland::Runtime;
use pinkstar_kit::widget::DragPayload;
use pinkstar_kit::WidgetId;

use super::Files;
use crate::clipboard::decode;
use crate::location::Location;
use crate::ops::Kind;
use crate::ui::crumbs::Crumbs;
use crate::ui::view::FileView;

/// What a drop of `sources` on `target` does; `None` when nothing would
/// change (files dropped where they already are).
pub fn drop_kind(sources: Vec<PathBuf>, target: &Location, mods: Modifiers) -> Option<Kind> {
    if sources.is_empty() {
        return None;
    }
    match target {
        Location::Trash => Some(Kind::Trash(sources)),
        Location::Dir(dest) => {
            // A folder dropped into itself or below itself would recurse.
            if sources.iter().any(|s| dest.starts_with(s)) {
                return None;
            }
            let here = sources.iter().all(|s| s.parent() == Some(dest.as_path()));
            if here {
                return None;
            }
            let dest = dest.clone();
            Some(if mods.ctrl {
                Kind::Copy { sources, dest }
            } else {
                Kind::Move { sources, dest }
            })
        }
    }
}

impl Files {
    pub(crate) fn dropped(
        &mut self,
        rt: &mut Runtime,
        wi: usize,
        src: WidgetId,
        payload: &DragPayload,
        target: Option<usize>,
    ) {
        if payload.mime != "text/uri-list" {
            return;
        }
        let Some(files) = decode(&payload.data) else {
            return;
        };
        let ids = self.wins[wi].ids;
        let win = self.wins[wi].win;
        let mods = rt
            .ui(win)
            .and_then(|app| app.widget::<FileView>(ids.view).map(FileView::drop_mods))
            .unwrap_or(Modifiers::NONE);
        let place = if src == ids.view {
            let folder = target.and_then(|pos| {
                let dir = self.path_of_tab(wi);
                self.view(rt, wi, |v, _| {
                    let e = v.model().get(pos)?;
                    if !e.dir_like {
                        return None;
                    }
                    match (&e.path, &dir) {
                        (Some(p), _) => Some(p.to_path_buf()),
                        (None, Some(d)) => Some(e.path_in(d)),
                        _ => None,
                    }
                })
                .flatten()
            });
            match folder {
                Some(f) => Some(Location::Dir(f)),
                None => Some(self.wins[wi].tabs.current().location.clone()),
            }
        } else if src == ids.sidebar {
            match target {
                Some(i) => self.side_drop_target(wi, i),
                None => {
                    self.add_bookmarks(rt, &files.paths);
                    return;
                }
            }
        } else if src == ids.tabstrip {
            target.and_then(|i| self.wins[wi].tabs.get(i).map(|t| t.location.clone()))
        } else if src == ids.crumbs {
            target.and_then(|i| {
                rt.ui(win)
                    .and_then(|app| app.widget::<Crumbs>(ids.crumbs))
                    .and_then(|c| c.location(i).cloned())
            })
        } else {
            None
        };
        let Some(place) = place else {
            return;
        };
        if let Some(kind) = drop_kind(files.paths, &place, mods) {
            self.spawn_job(rt, kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn moves_by_default_and_copies_with_ctrl() {
        let dest = Location::Dir(p("/b"));
        match drop_kind(vec![p("/a/x")], &dest, Modifiers::NONE) {
            Some(Kind::Move { sources, dest }) => {
                assert_eq!(sources, [p("/a/x")]);
                assert_eq!(dest, p("/b"));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            drop_kind(vec![p("/a/x")], &dest, Modifiers::CTRL),
            Some(Kind::Copy { .. })
        ));
        assert!(matches!(
            drop_kind(vec![p("/a/x")], &Location::Trash, Modifiers::NONE),
            Some(Kind::Trash(_))
        ));
    }

    #[test]
    fn ignores_drops_that_change_nothing() {
        let here = Location::Dir(p("/a"));
        assert!(drop_kind(vec![p("/a/x")], &here, Modifiers::NONE).is_none());
        let inside = Location::Dir(p("/a/x/y"));
        assert!(drop_kind(vec![p("/a/x")], &inside, Modifiers::NONE).is_none());
        assert!(drop_kind(Vec::new(), &here, Modifiers::NONE).is_none());
    }
}

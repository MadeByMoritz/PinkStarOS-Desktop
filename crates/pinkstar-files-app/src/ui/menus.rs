// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The menus of the main window and the context menus, built from a
//! snapshot of the window state so entries are enabled and checked
//! exactly when they apply.

use crate::text;
use pinkstar_files::listing::{SortKey, SortSpec};
use pinkstar_kit::widgets::{MenuBar, MenuItem};

use crate::launch::AppChoice;
use crate::state::ViewMode;

/// What the menus depend on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuState {
    pub can_back: bool,
    pub can_forward: bool,
    pub can_up: bool,
    /// Selected entries.
    pub selected: usize,
    /// One selected entry, and it is a folder.
    pub folder_selected: bool,
    pub in_trash: bool,
    /// The trash has items.
    pub trash_full: bool,
    /// The clipboard holds files.
    pub can_paste: bool,
    /// The current folder can be written to.
    pub writable: bool,
    pub undo: Option<&'static str>,
    pub redo: Option<&'static str>,
    pub show_hidden: bool,
    pub mode: ViewMode,
    pub sort: SortSpec,
    pub tabs: usize,
    pub searching: bool,
    pub bookmarked: bool,
}

fn act(label: &str, cmd: &str) -> MenuItem {
    MenuItem::action(label, cmd)
}

/// Adds or removes a bookmark, whichever makes sense.
fn bookmark(exists: bool, add: &str, remove: &str) -> MenuItem {
    if exists {
        act(text::M_BOOKMARK_REMOVE, remove).icon("edit-delete")
    } else {
        act(text::M_BOOKMARK_ADD, add).icon("bookmark-new")
    }
}

fn sort_menu(s: &MenuState) -> MenuItem {
    let key = |label: &str, cmd: &str, k: SortKey| MenuItem::radio(label, cmd, s.sort.key == k);
    MenuItem::submenu(
        text::M_SORT,
        vec![
            key(text::M_SORT_NAME, "sort-name", SortKey::Name),
            key(text::M_SORT_SIZE, "sort-size", SortKey::Size),
            key(text::M_SORT_TYPE, "sort-type", SortKey::Type),
            key(text::M_SORT_MODIFIED, "sort-modified", SortKey::Modified),
            MenuItem::separator(),
            MenuItem::check(
                text::M_SORT_DESCENDING,
                "sort-descending",
                s.sort.descending,
            ),
            MenuItem::check(
                text::M_SORT_DIRS_FIRST,
                "sort-dirs-first",
                s.sort.dirs_first,
            ),
        ],
    )
}

/// The menu bar of the main window.
pub fn menu_bar(s: &MenuState) -> MenuBar {
    let sel = s.selected > 0;
    let edit_here = s.writable && !s.in_trash;
    let undo = match s.undo {
        Some(l) => text::undo_of(l),
        None => text::M_UNDO.to_owned(),
    };
    let redo = match s.redo {
        Some(l) => text::redo_of(l),
        None => text::M_REDO.to_owned(),
    };
    MenuBar::new()
        .menu(
            text::MENU_FILE,
            vec![
                act(text::M_NEW_WINDOW, "new-window").shortcut(text::KEY_CTRL_N),
                act(text::M_NEW_TAB, "new-tab")
                    .icon("tab-new")
                    .shortcut(text::KEY_CTRL_T),
                MenuItem::separator(),
                act(text::M_NEW_FOLDER, "new-folder")
                    .icon("folder-new")
                    .shortcut(text::KEY_CTRL_SHIFT_N)
                    .enabled(edit_here),
                act(text::M_NEW_FILE, "new-file")
                    .icon("document-new")
                    .enabled(edit_here),
                MenuItem::separator(),
                act(text::M_OPEN, "open").enabled(sel),
                act(text::M_OPEN_TERMINAL, "terminal")
                    .icon("utilities-terminal")
                    .enabled(!s.in_trash),
                MenuItem::separator(),
                act(text::M_PROPERTIES, "properties")
                    .icon("document-properties")
                    .shortcut(text::KEY_ALT_ENTER),
                MenuItem::separator(),
                act(text::M_CLOSE_TAB, "close-tab")
                    .shortcut(text::KEY_CTRL_W)
                    .enabled(s.tabs > 1),
                act(text::M_QUIT, "quit").shortcut(text::KEY_CTRL_Q),
            ],
        )
        .menu(
            text::MENU_EDIT,
            vec![
                act(&undo, "undo")
                    .icon("edit-undo")
                    .shortcut(text::KEY_CTRL_Z)
                    .enabled(s.undo.is_some()),
                act(&redo, "redo")
                    .icon("edit-redo")
                    .shortcut(text::KEY_CTRL_SHIFT_Z)
                    .enabled(s.redo.is_some()),
                MenuItem::separator(),
                act(text::M_CUT, "cut")
                    .icon("edit-cut")
                    .shortcut(text::KEY_CTRL_X)
                    .enabled(sel && !s.in_trash),
                act(text::M_COPY, "copy")
                    .icon("edit-copy")
                    .shortcut(text::KEY_CTRL_C)
                    .enabled(sel && !s.in_trash),
                act(text::M_PASTE, "paste")
                    .icon("edit-paste")
                    .shortcut(text::KEY_CTRL_V)
                    .enabled(s.can_paste && edit_here),
                MenuItem::separator(),
                act(text::M_RENAME, "rename")
                    .icon("edit-rename")
                    .shortcut("F2")
                    .enabled(s.selected == 1 && !s.in_trash),
                act(text::M_TRASH, "trash")
                    .icon("user-trash")
                    .shortcut(text::KEY_DELETE)
                    .enabled(sel && !s.in_trash),
                act(text::M_DELETE, "delete")
                    .icon("edit-delete")
                    .shortcut(text::KEY_SHIFT_DELETE)
                    .enabled(sel),
                MenuItem::separator(),
                act(text::M_SELECT_ALL, "select-all")
                    .icon("edit-select-all")
                    .shortcut(text::KEY_CTRL_A),
                act(text::M_INVERT, "invert-selection").shortcut(text::KEY_CTRL_SHIFT_I),
                MenuItem::separator(),
                act(text::M_SEARCH, "search")
                    .icon("edit-find")
                    .shortcut(text::KEY_CTRL_F)
                    .enabled(!s.in_trash),
            ],
        )
        .menu(
            text::MENU_VIEW,
            vec![
                MenuItem::radio(text::M_DETAILS, "details", s.mode == ViewMode::Details)
                    .shortcut(text::KEY_CTRL_1),
                MenuItem::radio(text::M_ICONS, "icons", s.mode == ViewMode::Icons)
                    .shortcut(text::KEY_CTRL_2),
                MenuItem::separator(),
                sort_menu(s),
                MenuItem::check(text::M_HIDDEN, "hidden", s.show_hidden).shortcut(text::KEY_CTRL_H),
                MenuItem::separator(),
                act(text::M_ZOOM_IN, "zoom-in").shortcut(text::KEY_CTRL_PLUS),
                act(text::M_ZOOM_OUT, "zoom-out").shortcut(text::KEY_CTRL_MINUS),
                act(text::M_ZOOM_RESET, "zoom-reset").shortcut(text::KEY_CTRL_0),
                MenuItem::separator(),
                act(text::M_RELOAD, "reload")
                    .icon("view-refresh")
                    .shortcut("F5"),
            ],
        )
        .menu(
            text::MENU_GO,
            vec![
                act(text::M_BACK, "back")
                    .icon("go-previous")
                    .shortcut(text::KEY_ALT_LEFT)
                    .enabled(s.can_back),
                act(text::M_FORWARD, "forward")
                    .icon("go-next")
                    .shortcut(text::KEY_ALT_RIGHT)
                    .enabled(s.can_forward),
                act(text::M_UP, "up")
                    .icon("go-up")
                    .shortcut(text::KEY_ALT_UP)
                    .enabled(s.can_up),
                MenuItem::separator(),
                act(text::M_HOME, "home")
                    .icon("user-home")
                    .shortcut(text::KEY_ALT_HOME),
                act(text::M_GO_TRASH, "go-trash").icon("user-trash"),
                act(text::M_LOCATION, "location").shortcut(text::KEY_CTRL_L),
                MenuItem::separator(),
                bookmark(s.bookmarked, "bookmark-add", "bookmark-remove")
                    .shortcut(text::KEY_CTRL_D)
                    .enabled(!s.in_trash),
            ],
        )
        .menu(
            text::MENU_HELP,
            vec![
                act(text::M_SHORTCUTS, "shortcuts").shortcut("F1"),
                act(text::M_ABOUT, "about"),
            ],
        )
}

/// What a context menu was opened on.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Selected entries of the view.
    Items {
        count: usize,
        /// One folder (or link to one).
        folder: bool,
        /// Every one of them has a bookmark.
        bookmarked: bool,
        /// Applications for "open with", the default first.
        apps: Vec<AppChoice>,
    },
    /// Free space of the view.
    Background,
}

/// The context menu of the folder view.
pub fn view_menu(s: &MenuState, t: &Target) -> Vec<MenuItem> {
    let edit_here = s.writable && !s.in_trash;
    match (t, s.in_trash) {
        (Target::Items { count, .. }, true) => vec![
            act(text::M_RESTORE, "restore").icon("edit-undo"),
            act(text::M_DELETE, "delete").icon("edit-delete"),
            MenuItem::separator(),
            act(text::M_PROPERTIES, "properties")
                .icon("document-properties")
                .enabled(*count > 0),
        ],
        (Target::Background, true) => vec![
            act(text::M_EMPTY_TRASH, "empty-trash")
                .icon("user-trash")
                .enabled(s.trash_full),
            MenuItem::separator(),
            act(text::M_SELECT_ALL, "select-all"),
        ],
        (
            Target::Items {
                count,
                folder,
                bookmarked,
                apps,
            },
            false,
        ) => {
            let mut items = Vec::new();
            let open = match (folder, apps.first()) {
                (true, _) => text::M_OPEN.to_owned(),
                (false, Some(a)) => text::open_with_app(a.name.replace('&', "&&")),
                (false, None) => text::M_OPEN.to_owned(),
            };
            items.push(act(&open, "open"));
            if !folder {
                let mut with: Vec<MenuItem> = apps
                    .iter()
                    .map(|a| {
                        let mut m = act(&a.name.replace('&', "&&"), &format!("open-with:{}", a.id));
                        if let Some(icon) = &a.icon {
                            m = m.icon(icon);
                        }
                        m
                    })
                    .collect();
                if !with.is_empty() {
                    with.push(MenuItem::separator());
                }
                with.push(act(text::M_OTHER_APP, "open-with-other"));
                items.push(MenuItem::submenu(text::M_OPEN_WITH, with));
            }
            if *folder {
                items.push(act(text::M_OPEN_IN_TAB, "open-in-tab").icon("tab-new"));
                items.push(act(text::M_OPEN_TERMINAL, "terminal-here").icon("utilities-terminal"));
            }
            items.extend([
                MenuItem::separator(),
                act(text::M_CUT, "cut")
                    .icon("edit-cut")
                    .shortcut(text::KEY_CTRL_X),
                act(text::M_COPY, "copy")
                    .icon("edit-copy")
                    .shortcut(text::KEY_CTRL_C),
            ]);
            if *folder && s.can_paste {
                items.push(act(text::M_PASTE_INTO, "paste-into").icon("edit-paste"));
            }
            items.extend([
                MenuItem::separator(),
                act(text::M_RENAME, "rename")
                    .icon("edit-rename")
                    .shortcut("F2")
                    .enabled(*count == 1),
                act(text::M_TRASH, "trash")
                    .icon("user-trash")
                    .shortcut(text::KEY_DELETE),
                MenuItem::separator(),
                bookmark(*bookmarked, "bookmark-items", "unbookmark-items"),
                MenuItem::separator(),
                act(text::M_PROPERTIES, "properties")
                    .icon("document-properties")
                    .shortcut(text::KEY_ALT_ENTER),
            ]);
            items
        }
        (Target::Background, false) => vec![
            act(text::M_NEW_FOLDER, "new-folder")
                .icon("folder-new")
                .enabled(edit_here),
            act(text::M_NEW_FILE, "new-file")
                .icon("document-new")
                .enabled(edit_here),
            MenuItem::separator(),
            act(text::M_PASTE, "paste")
                .icon("edit-paste")
                .shortcut(text::KEY_CTRL_V)
                .enabled(s.can_paste && edit_here),
            act(text::M_SELECT_ALL, "select-all").shortcut(text::KEY_CTRL_A),
            MenuItem::separator(),
            sort_menu(s),
            MenuItem::check(text::M_HIDDEN, "hidden", s.show_hidden),
            MenuItem::separator(),
            act(text::M_OPEN_TERMINAL, "terminal").icon("utilities-terminal"),
            bookmark(s.bookmarked, "bookmark-add", "bookmark-remove"),
            act(text::M_PROPERTIES, "properties").icon("document-properties"),
        ],
    }
}

/// Kinds of sidebar rows, for their context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideKind {
    Place,
    Trash,
    Bookmark,
    Drive { mounted: bool, ejectable: bool },
}

pub fn side_menu(kind: SideKind, trash_full: bool) -> Vec<MenuItem> {
    let open = vec![
        act(text::M_OPEN, "side-open"),
        act(text::M_OPEN_IN_TAB, "side-open-tab").icon("tab-new"),
    ];
    let mut items = open;
    match kind {
        SideKind::Place => {
            items.push(MenuItem::separator());
            items.push(act(text::M_PROPERTIES, "side-properties").icon("document-properties"));
        }
        SideKind::Trash => {
            items.push(MenuItem::separator());
            items.push(
                act(text::M_EMPTY_TRASH, "empty-trash")
                    .icon("user-trash")
                    .enabled(trash_full),
            );
        }
        SideKind::Bookmark => {
            items.push(MenuItem::separator());
            items.push(act(text::M_RENAME, "side-rename").icon("edit-rename"));
            items.push(act(text::M_REMOVE, "side-remove").icon("edit-delete"));
        }
        SideKind::Drive { mounted, ejectable } => {
            items.push(MenuItem::separator());
            if mounted {
                items.push(act(text::M_UNMOUNT, "side-unmount").icon("media-unmount"));
            } else {
                items.push(act(text::M_MOUNT, "side-mount").icon("media-mount"));
            }
            items.push(
                act(text::M_EJECT, "side-eject")
                    .icon("media-eject")
                    .enabled(ejectable),
            );
        }
    }
    items
}

/// Context menu of a tab.
pub fn tab_menu(tabs: usize) -> Vec<MenuItem> {
    vec![
        act(text::M_NEW_TAB, "new-tab").icon("tab-new"),
        MenuItem::separator(),
        act(text::M_CLOSE_TAB, "close-tab").enabled(tabs > 1),
        act(text::M_CLOSE_OTHER_TABS, "close-other-tabs").enabled(tabs > 1),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| i.command().to_owned())
            .filter(|c| !c.is_empty())
            .collect()
    }

    fn state() -> MenuState {
        MenuState {
            writable: true,
            tabs: 1,
            ..MenuState::default()
        }
    }

    #[test]
    fn bookmarks_are_added_or_removed() {
        let s = MenuState::default();
        let has = |bookmarked, cmd: &str| {
            let t = Target::Items {
                count: 2,
                folder: false,
                bookmarked,
                apps: Vec::new(),
            };
            commands(&view_menu(&s, &t)).iter().any(|c| c == cmd)
        };
        assert!(has(false, "bookmark-items") && !has(false, "unbookmark-items"));
        assert!(has(true, "unbookmark-items") && !has(true, "bookmark-items"));
    }

    #[test]
    fn trash_items_offer_restore_and_delete_only() {
        let mut s = state();
        s.in_trash = true;
        let t = Target::Items {
            count: 2,
            folder: false,
            bookmarked: false,
            apps: Vec::new(),
        };
        let c = commands(&view_menu(&s, &t));
        assert!(c.contains(&"restore".to_owned()));
        assert!(c.contains(&"delete".to_owned()));
        assert!(!c.contains(&"cut".to_owned()));
        let c = commands(&view_menu(&s, &Target::Background));
        assert!(c.contains(&"empty-trash".to_owned()));
    }

    #[test]
    fn files_get_open_with_and_folders_a_tab() {
        let s = state();
        let app = AppChoice {
            id: "org.example.Viewer".into(),
            name: "Bild & Ton".into(),
            icon: None,
        };
        let file = view_menu(
            &s,
            &Target::Items {
                count: 1,
                folder: false,
                bookmarked: false,
                apps: vec![app],
            },
        );
        assert_eq!(file[0].label(), "Öffnen mit Bild & Ton");
        assert!(commands(&file).iter().all(|c| c != "open-in-tab"));
        let folder = view_menu(
            &s,
            &Target::Items {
                count: 1,
                folder: true,
                bookmarked: false,
                apps: Vec::new(),
            },
        );
        assert!(commands(&folder).contains(&"open-in-tab".to_owned()));
    }

    #[test]
    fn drives_offer_mount_or_unmount() {
        let c = commands(&side_menu(
            SideKind::Drive {
                mounted: false,
                ejectable: true,
            },
            false,
        ));
        assert!(c.contains(&"side-mount".to_owned()));
        let c = commands(&side_menu(
            SideKind::Drive {
                mounted: true,
                ejectable: false,
            },
            false,
        ));
        assert!(c.contains(&"side-unmount".to_owned()));
        assert!(commands(&side_menu(SideKind::Bookmark, false)).contains(&"side-remove".to_owned()));
    }
}

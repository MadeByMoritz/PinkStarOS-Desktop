// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The menus of the main window and the context menus, built from a
//! snapshot of the window state so entries are enabled and checked
//! exactly when they apply.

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

fn sort_menu(s: &MenuState) -> MenuItem {
    let key = |label: &str, cmd: &str, k: SortKey| MenuItem::radio(label, cmd, s.sort.key == k);
    MenuItem::submenu(
        "&Sortieren nach",
        vec![
            key("&Name", "sort-name", SortKey::Name),
            key("&Größe", "sort-size", SortKey::Size),
            key("&Typ", "sort-type", SortKey::Type),
            key("Ä&nderungsdatum", "sort-modified", SortKey::Modified),
            MenuItem::separator(),
            MenuItem::check("&Absteigend", "sort-descending", s.sort.descending),
            MenuItem::check("&Ordner zuerst", "sort-dirs-first", s.sort.dirs_first),
        ],
    )
}

/// The menu bar of the main window.
pub fn menu_bar(s: &MenuState) -> MenuBar {
    let sel = s.selected > 0;
    let edit_here = s.writable && !s.in_trash;
    let undo = match s.undo {
        Some(l) => format!("&Rückgängig: {l}"),
        None => "&Rückgängig".to_owned(),
    };
    let redo = match s.redo {
        Some(l) => format!("&Wiederholen: {l}"),
        None => "&Wiederholen".to_owned(),
    };
    MenuBar::new()
        .menu(
            "&Datei",
            vec![
                act("Neues &Fenster", "new-window").shortcut("Strg+N"),
                act("Neuer &Tab", "new-tab")
                    .icon("tab-new")
                    .shortcut("Strg+T"),
                MenuItem::separator(),
                act("Neuer &Ordner …", "new-folder")
                    .icon("folder-new")
                    .shortcut("Strg+Umschalt+N")
                    .enabled(edit_here),
                act("Neue leere &Datei …", "new-file")
                    .icon("document-new")
                    .enabled(edit_here),
                MenuItem::separator(),
                act("Ö&ffnen", "open").enabled(sel),
                act("Im &Terminal öffnen", "terminal")
                    .icon("utilities-terminal")
                    .enabled(!s.in_trash),
                MenuItem::separator(),
                act("&Eigenschaften", "properties")
                    .icon("document-properties")
                    .shortcut("Alt+Eingabe"),
                MenuItem::separator(),
                act("Tab &schließen", "close-tab")
                    .shortcut("Strg+W")
                    .enabled(s.tabs > 1),
                act("&Beenden", "quit").shortcut("Strg+Q"),
            ],
        )
        .menu(
            "&Bearbeiten",
            vec![
                act(&undo, "undo")
                    .icon("edit-undo")
                    .shortcut("Strg+Z")
                    .enabled(s.undo.is_some()),
                act(&redo, "redo")
                    .icon("edit-redo")
                    .shortcut("Strg+Umschalt+Z")
                    .enabled(s.redo.is_some()),
                MenuItem::separator(),
                act("&Ausschneiden", "cut")
                    .icon("edit-cut")
                    .shortcut("Strg+X")
                    .enabled(sel && !s.in_trash),
                act("&Kopieren", "copy")
                    .icon("edit-copy")
                    .shortcut("Strg+C")
                    .enabled(sel && !s.in_trash),
                act("&Einfügen", "paste")
                    .icon("edit-paste")
                    .shortcut("Strg+V")
                    .enabled(s.can_paste && edit_here),
                MenuItem::separator(),
                act("&Umbenennen …", "rename")
                    .icon("edit-rename")
                    .shortcut("F2")
                    .enabled(s.selected == 1 && !s.in_trash),
                act("In den &Papierkorb", "trash")
                    .icon("user-trash")
                    .shortcut("Entf")
                    .enabled(sel && !s.in_trash),
                act("Endgültig &löschen …", "delete")
                    .icon("edit-delete")
                    .shortcut("Umschalt+Entf")
                    .enabled(sel),
                MenuItem::separator(),
                act("&Alles auswählen", "select-all")
                    .icon("edit-select-all")
                    .shortcut("Strg+A"),
                act("Auswahl u&mkehren", "invert-selection").shortcut("Strg+Umschalt+I"),
                MenuItem::separator(),
                act("&Suchen …", "search")
                    .icon("edit-find")
                    .shortcut("Strg+F")
                    .enabled(!s.in_trash),
            ],
        )
        .menu(
            "&Ansicht",
            vec![
                MenuItem::radio("&Details", "details", s.mode == ViewMode::Details)
                    .shortcut("Strg+1"),
                MenuItem::radio("&Symbole", "icons", s.mode == ViewMode::Icons).shortcut("Strg+2"),
                MenuItem::separator(),
                sort_menu(s),
                MenuItem::check("&Versteckte Dateien", "hidden", s.show_hidden).shortcut("Strg+H"),
                MenuItem::separator(),
                act("Ver&größern", "zoom-in").shortcut("Strg++"),
                act("Ver&kleinern", "zoom-out").shortcut("Strg+-"),
                act("&Normalgröße", "zoom-reset").shortcut("Strg+0"),
                MenuItem::separator(),
                act("&Neu laden", "reload")
                    .icon("view-refresh")
                    .shortcut("F5"),
            ],
        )
        .menu(
            "&Gehe zu",
            vec![
                act("&Zurück", "back")
                    .icon("go-previous")
                    .shortcut("Alt+Links")
                    .enabled(s.can_back),
                act("&Vor", "forward")
                    .icon("go-next")
                    .shortcut("Alt+Rechts")
                    .enabled(s.can_forward),
                act("Ü&bergeordneter Ordner", "up")
                    .icon("go-up")
                    .shortcut("Alt+Hoch")
                    .enabled(s.can_up),
                MenuItem::separator(),
                act("&Persönlicher Ordner", "home")
                    .icon("user-home")
                    .shortcut("Alt+Pos1"),
                act("Papier&korb", "go-trash").icon("user-trash"),
                act("&Ort eingeben …", "location").shortcut("Strg+L"),
                MenuItem::separator(),
                act("&Lesezeichen hinzufügen", "bookmark-add")
                    .icon("bookmark-new")
                    .shortcut("Strg+D")
                    .enabled(!s.in_trash && !s.bookmarked),
            ],
        )
        .menu(
            "&Hilfe",
            vec![
                act("&Tastenkürzel", "shortcuts").shortcut("F1"),
                act("Ü&ber Dateien", "about"),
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
            act("&Wiederherstellen", "restore").icon("edit-undo"),
            act("Endgültig &löschen …", "delete").icon("edit-delete"),
            MenuItem::separator(),
            act("&Eigenschaften", "properties")
                .icon("document-properties")
                .enabled(*count > 0),
        ],
        (Target::Background, true) => vec![
            act("Papierkorb &leeren …", "empty-trash")
                .icon("user-trash")
                .enabled(s.trash_full),
            MenuItem::separator(),
            act("&Alles auswählen", "select-all"),
        ],
        (
            Target::Items {
                count,
                folder,
                apps,
            },
            false,
        ) => {
            let mut items = Vec::new();
            let open = match (folder, apps.first()) {
                (true, _) => "Ö&ffnen".to_owned(),
                (false, Some(a)) => format!("Ö&ffnen mit {}", a.name.replace('&', "&&")),
                (false, None) => "Ö&ffnen".to_owned(),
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
                with.push(act("&Andere Anwendung …", "open-with-other"));
                items.push(MenuItem::submenu("Öffnen &mit", with));
            }
            if *folder {
                items.push(act("In neuem &Tab öffnen", "open-in-tab").icon("tab-new"));
                items.push(act("Im &Terminal öffnen", "terminal-here").icon("utilities-terminal"));
            }
            items.extend([
                MenuItem::separator(),
                act("&Ausschneiden", "cut")
                    .icon("edit-cut")
                    .shortcut("Strg+X"),
                act("&Kopieren", "copy")
                    .icon("edit-copy")
                    .shortcut("Strg+C"),
            ]);
            if *folder && s.can_paste {
                items.push(act("In den Ordner &einfügen", "paste-into").icon("edit-paste"));
            }
            items.extend([
                MenuItem::separator(),
                act("&Umbenennen …", "rename")
                    .icon("edit-rename")
                    .shortcut("F2")
                    .enabled(*count == 1),
                act("In den &Papierkorb", "trash")
                    .icon("user-trash")
                    .shortcut("Entf"),
                MenuItem::separator(),
                act("&Eigenschaften", "properties")
                    .icon("document-properties")
                    .shortcut("Alt+Eingabe"),
            ]);
            items
        }
        (Target::Background, false) => vec![
            act("Neuer &Ordner …", "new-folder")
                .icon("folder-new")
                .enabled(edit_here),
            act("Neue leere &Datei …", "new-file")
                .icon("document-new")
                .enabled(edit_here),
            MenuItem::separator(),
            act("&Einfügen", "paste")
                .icon("edit-paste")
                .shortcut("Strg+V")
                .enabled(s.can_paste && edit_here),
            act("&Alles auswählen", "select-all").shortcut("Strg+A"),
            MenuItem::separator(),
            sort_menu(s),
            MenuItem::check("&Versteckte Dateien", "hidden", s.show_hidden),
            MenuItem::separator(),
            act("Im &Terminal öffnen", "terminal").icon("utilities-terminal"),
            act("&Eigenschaften", "properties").icon("document-properties"),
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
        act("Ö&ffnen", "side-open"),
        act("In neuem &Tab öffnen", "side-open-tab").icon("tab-new"),
    ];
    let mut items = open;
    match kind {
        SideKind::Place => {
            items.push(MenuItem::separator());
            items.push(act("&Eigenschaften", "side-properties").icon("document-properties"));
        }
        SideKind::Trash => {
            items.push(MenuItem::separator());
            items.push(
                act("Papierkorb &leeren …", "empty-trash")
                    .icon("user-trash")
                    .enabled(trash_full),
            );
        }
        SideKind::Bookmark => {
            items.push(MenuItem::separator());
            items.push(act("&Umbenennen …", "side-rename").icon("edit-rename"));
            items.push(act("&Entfernen", "side-remove").icon("edit-delete"));
        }
        SideKind::Drive { mounted, ejectable } => {
            items.push(MenuItem::separator());
            if mounted {
                items.push(act("&Aushängen", "side-unmount").icon("media-unmount"));
            } else {
                items.push(act("&Einhängen", "side-mount").icon("media-mount"));
            }
            items.push(
                act("Aus&werfen", "side-eject")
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
        act("Neuer &Tab", "new-tab").icon("tab-new"),
        MenuItem::separator(),
        act("Tab &schließen", "close-tab").enabled(tabs > 1),
        act("&Andere Tabs schließen", "close-other-tabs").enabled(tabs > 1),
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
    fn trash_items_offer_restore_and_delete_only() {
        let mut s = state();
        s.in_trash = true;
        let t = Target::Items {
            count: 2,
            folder: false,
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

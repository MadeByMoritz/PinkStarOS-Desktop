// SPDX-License-Identifier: LicenseRef-MOL-1.0

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pinkstar_files::listing::NaturalKey;
use pinkstar_files::FileKind;
use pinkstar_kit::event::Event;
use pinkstar_kit::layout::Flex;
use pinkstar_kit::theme::Theme;
use pinkstar_kit::{App, WidgetId};
use pinkstar_xdg::basedir::UserDirs;
use pinkstar_xdg::mime::MimeDb;

use super::*;

/// Every character is 10 px wide.
fn tens(s: &str) -> f32 {
    s.chars().count() as f32 * 10.0
}

fn lines_of(name: &str, room: f32, max: usize) -> Vec<&str> {
    break_name(name, room, max, &mut tens)
        .spans
        .into_iter()
        .map(|r| &name[r])
        .collect()
}

#[test]
fn short_names_stay_on_one_line() {
    let l = break_name("abc", 100.0, 2, &mut tens);
    assert_eq!(l.spans, vec![0..3]);
    assert_eq!(l.widths, vec![30.0]);
    assert!(!l.cut);
    assert_eq!(l.width(2, 100.0), 30.0);
}

#[test]
fn names_break_at_spaces_dashes_and_before_dots() {
    assert_eq!(lines_of("Urlaub Sommer", 80.0, 2), ["Urlaub", "Sommer"]);
    assert_eq!(
        lines_of("foto-2024-07.jpg", 100.0, 3),
        ["foto-2024-", "07.jpg"]
    );
    assert_eq!(
        lines_of("bericht.final.pdf", 120.0, 2),
        ["bericht", ".final.pdf"]
    );
}

#[test]
fn long_words_break_anywhere_and_overflow_is_marked() {
    let l = break_name("abcdefghijklmnop", 50.0, 2, &mut tens);
    let parts: Vec<_> = l
        .spans
        .iter()
        .map(|r| &"abcdefghijklmnop"[r.clone()])
        .collect();
    assert_eq!(parts, ["abcde", "fghij"]);
    assert!(l.cut);
    assert!(l.truncated(2));
    // A truncated name takes the whole room for its ellipsis.
    assert_eq!(l.width(2, 50.0), 50.0);
    // At least one character goes on a line even if it does not fit.
    assert_eq!(lines_of("WW", 5.0, 3), ["W", "W"]);
}

#[test]
fn columns_map_to_sort_keys_and_back() {
    for c in 0..COLUMN_COUNT {
        assert_eq!(key_column(column_key(c)), c);
    }
    assert_eq!(column_title(2, Listing::Folder), "Typ");
    assert_eq!(column_title(2, Listing::Search), "Ort");
    assert_eq!(column_title(3, Listing::Trash), "Gelöscht");
    assert_eq!(column_title(3, Listing::Search), "Geändert");
}

#[test]
fn places_show_home_as_tilde() {
    let home = Path::new("/home/u");
    assert_eq!(paint::tilde(Path::new("/home/u"), home), "~");
    assert_eq!(paint::tilde(Path::new("/home/u/Bilder"), home), "~/Bilder");
    assert_eq!(paint::tilde(Path::new("/etc"), home), "/etc");
}

fn entry(name: &str, dir: bool, size: u64) -> Entry {
    Entry {
        name: name.into(),
        raw: None,
        key: NaturalKey::new(name),
        mime: Arc::from(if dir { "inode/directory" } else { "text/plain" }),
        size,
        modified: None,
        mode: 0o644,
        uid: 0,
        kind: if dir {
            FileKind::Directory
        } else {
            FileKind::File
        },
        dir_like: dir,
        hidden: false,
        symlink: false,
        broken: false,
        path: None,
        trash: None,
    }
}

fn deps() -> ViewDeps {
    let home = Path::new("/nirgendwo");
    let dirs = UserDirs::parse(b"", home);
    ViewDeps {
        icons: Rc::new(RefCell::new(Icons::new(
            Arc::new(MimeDb::default()),
            home,
            &dirs,
        ))),
        describe: Rc::new(RefCell::new(MimeText::new(Vec::new()))),
        thumbs: Rc::new(RefCell::new(ThumbStore::new(1 << 20))),
        thumbnailer: None,
        cache_root: PathBuf::from("/nirgendwo/.cache/thumbnails"),
        home: PathBuf::from("/nirgendwo"),
    }
}

struct Rig {
    app: App,
    id: WidgetId,
    now: Instant,
}

impl Rig {
    /// A view of a folder with `dirs` folders and `files` files.
    fn new(dirs: usize, files: usize) -> Self {
        let mut model = DirModel::new(SortSpec::default(), false);
        let mut batch: Vec<Entry> = (0..dirs)
            .map(|i| entry(&format!("ordner {i}"), true, 0))
            .collect();
        batch.extend((0..files).map(|i| entry(&format!("datei {i}.txt"), false, i as u64 * 100)));
        model.extend(batch);
        let mut view = FileView::new(model, deps());
        view.dir = Some(PathBuf::from("/nirgendwo"));
        let mut app = App::new(Theme::default(), Size::new(640.0, 400.0), 1.0)
            .unwrap_or_else(|| panic!("no frame"));
        let root = app.add(Flex::column());
        let id = app.add_child(root, view);
        app.update_props(id, |p| p.flex = 1.0);
        app.set_root(root);
        app.render();
        app.set_focus(Some(id));
        Self {
            app,
            id,
            now: Instant::now(),
        }
    }

    fn view(&self) -> &FileView {
        self.app
            .widget::<FileView>(self.id)
            .unwrap_or_else(|| panic!("no view"))
    }

    fn with<R>(&mut self, f: impl FnOnce(&mut FileView, &mut Cx<'_>) -> R) -> R {
        let r = self
            .app
            .with_widget::<FileView, R>(self.id, f)
            .unwrap_or_else(|| panic!("no view"));
        self.app.render();
        r
    }

    fn tick(&mut self) -> Instant {
        self.now += Duration::from_millis(600);
        self.now
    }

    /// The middle of an entry on screen.
    fn at(&self, pos: usize) -> Point {
        let r = self.view().item_rect(pos);
        Point::new(r.x + 60.0, r.y + r.h / 2.0)
    }

    fn button(&mut self, pos: Point, button: MouseButton, mods: Modifiers, now: Instant) {
        self.app.handle(Event::Modifiers(mods), now);
        self.app.handle(Event::PointerMove(pos), now);
        for pressed in [true, false] {
            self.app.handle(
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                },
                now,
            );
        }
        self.app.handle(Event::Modifiers(Modifiers::NONE), now);
        self.app.render();
    }

    fn click(&mut self, pos: Point, mods: Modifiers) {
        let now = self.tick();
        self.button(pos, MouseButton::Left, mods, now);
    }

    fn key(&mut self, keysym: Keysym, mods: Modifiers) {
        let now = self.tick();
        self.app
            .handle(Event::Key(KeyEvent::press(keysym, mods)), now);
        self.app.render();
    }

    fn typed(&mut self, text: &str) {
        for c in text.chars() {
            let now = self.now + Duration::from_millis(50);
            self.now = now;
            self.app.handle(Event::Key(KeyEvent::typed(c)), now);
        }
        self.app.render();
    }

    fn selected(&self) -> Vec<usize> {
        self.view().model().selected_positions()
    }

    fn actions(&mut self) -> Vec<ActionKind> {
        self.app
            .take_actions()
            .into_iter()
            .map(|a| a.kind)
            .collect()
    }
}

const CTRL: Modifiers = Modifiers {
    ctrl: true,
    ..Modifiers::NONE
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::NONE
};

#[test]
fn clicks_select_like_a_desktop_list() {
    let mut rig = Rig::new(2, 8);
    rig.click(rig.at(1), Modifiers::NONE);
    assert_eq!(rig.selected(), [1]);
    rig.click(rig.at(4), SHIFT);
    assert_eq!(rig.selected(), [1, 2, 3, 4]);
    rig.click(rig.at(2), CTRL);
    assert_eq!(rig.selected(), [1, 3, 4]);
    // A plain click in a selection keeps it for a drag and narrows it on
    // release.
    rig.click(rig.at(3), Modifiers::NONE);
    assert_eq!(rig.selected(), [3]);
    assert!(rig.actions().contains(&ActionKind::Selected(Some(3))));
}

#[test]
fn double_click_and_enter_open() {
    let mut rig = Rig::new(1, 3);
    let now = rig.tick();
    let p = rig.at(2);
    rig.button(p, MouseButton::Left, Modifiers::NONE, now);
    rig.button(
        p,
        MouseButton::Left,
        Modifiers::NONE,
        now + Duration::from_millis(80),
    );
    assert!(rig.actions().contains(&ActionKind::Activated(2)));
    rig.key(Keysym::UP, Modifiers::NONE);
    rig.key(Keysym::RETURN, Modifiers::NONE);
    assert!(rig.actions().contains(&ActionKind::Activated(1)));
}

#[test]
fn keys_move_and_extend() {
    let mut rig = Rig::new(0, 30);
    rig.key(Keysym::DOWN, Modifiers::NONE);
    assert_eq!(rig.selected(), [0]);
    rig.key(Keysym::DOWN, SHIFT);
    rig.key(Keysym::DOWN, SHIFT);
    assert_eq!(rig.selected(), [0, 1, 2]);
    rig.key(Keysym::END, Modifiers::NONE);
    assert_eq!(rig.selected(), [29]);
    // The last row was scrolled into view.
    let view = rig.view().scroller.view();
    assert!(rig.view().item_rect(29).bottom() <= view.bottom() + 0.5);
    rig.key(Keysym::HOME, Modifiers::NONE);
    assert_eq!(rig.view().model().current(), Some(0));
}

#[test]
fn typing_jumps_to_names() {
    let mut rig = Rig::new(3, 3);
    rig.typed("da");
    let cur = rig.view().model().current();
    let name = cur
        .and_then(|c| rig.view().model().get(c))
        .map(|e| e.name.to_string());
    assert_eq!(name.as_deref(), Some("datei 0.txt"));
    // The same letter again, later, cycles.
    rig.now += Duration::from_secs(2);
    rig.typed("o");
    rig.now += Duration::from_millis(100);
    rig.typed("o");
    assert_eq!(rig.view().model().current(), Some(1));
}

#[test]
fn header_clicks_sort() {
    let mut rig = Rig::new(0, 5);
    let header = rig.view().header;
    let (x, w) = rig.view().spans(0.0)[1];
    let p = Point::new(x + w / 2.0, header.y + header.h / 2.0);
    rig.click(p, Modifiers::NONE);
    assert_eq!(rig.view().model().sort().key, SortKey::Size);
    assert!(rig.actions().contains(&ActionKind::Sorted {
        column: 1,
        ascending: true
    }));
    rig.click(p, Modifiers::NONE);
    assert!(rig.view().model().sort().descending);
    let first = rig.view().model().get(0).map(|e| e.size);
    assert_eq!(first, Some(400));
}

#[test]
fn header_edges_resize_columns() {
    let mut rig = Rig::new(0, 2);
    let header = rig.view().header;
    let (x, w) = rig.view().spans(0.0)[0];
    let from = Point::new(x + w, header.y + header.h / 2.0);
    let to = Point::new(from.x + 40.0, from.y);
    let now = rig.tick();
    rig.app.handle(Event::PointerMove(from), now);
    rig.app.handle(
        Event::PointerButton {
            pos: from,
            button: MouseButton::Left,
            pressed: true,
        },
        now,
    );
    rig.app.handle(Event::PointerMove(to), now);
    rig.app.handle(
        Event::PointerButton {
            pos: to,
            button: MouseButton::Left,
            pressed: false,
        },
        now,
    );
    assert_eq!(rig.view().columns()[0], (w + 40.0).round());
}

#[test]
fn a_band_from_empty_space_selects_what_it_touches() {
    let mut rig = Rig::new(0, 4);
    rig.click(rig.at(0), Modifiers::NONE);
    let view = rig.view().scroller.view();
    let from = Point::new(view.x + 200.0, view.bottom() - 4.0);
    let to = rig.at(1);
    let now = rig.tick();
    rig.app.handle(Event::PointerMove(from), now);
    rig.app.handle(
        Event::PointerButton {
            pos: from,
            button: MouseButton::Left,
            pressed: true,
        },
        now,
    );
    rig.app.handle(Event::PointerMove(to), now);
    assert_eq!(rig.selected(), [1, 2, 3]);
    rig.app.handle(
        Event::PointerButton {
            pos: to,
            button: MouseButton::Left,
            pressed: false,
        },
        now,
    );
    assert!(rig.view().band.is_none());
}

#[test]
fn context_and_middle_clicks_report() {
    let mut rig = Rig::new(2, 2);
    let now = rig.tick();
    rig.button(rig.at(0), MouseButton::Middle, Modifiers::NONE, now);
    assert!(rig
        .actions()
        .contains(&ActionKind::Menu("open-in-tab".into())));
    let now = rig.tick();
    let p = rig.at(3);
    rig.button(p, MouseButton::Right, Modifiers::NONE, now);
    assert!(rig.actions().contains(&ActionKind::ContextMenu {
        pos: p,
        row: Some(3)
    }));
    assert_eq!(rig.selected(), [3]);
    let view = rig.view().scroller.view();
    let empty = Point::new(view.x + 100.0, view.bottom() - 4.0);
    let now = rig.tick();
    rig.button(empty, MouseButton::Right, Modifiers::NONE, now);
    assert!(rig.actions().contains(&ActionKind::ContextMenu {
        pos: empty,
        row: None
    }));
    assert!(rig.selected().is_empty());
}

#[test]
fn rename_preselects_the_stem_and_submits() {
    let mut rig = Rig::new(0, 3);
    rig.with(|v, cx| v.start_rename(cx, 1));
    assert!(rig.view().renaming());
    rig.typed("neu");
    rig.key(Keysym::RETURN, Modifiers::NONE);
    assert!(!rig.view().renaming());
    assert!(rig
        .actions()
        .contains(&ActionKind::Submitted("neu.txt".into())));
    let renamed = rig.with(|v, _| v.take_renamed());
    assert_eq!(
        renamed,
        Some((OsString::from("datei 1.txt"), "neu.txt".to_owned()))
    );
}

#[test]
fn rename_refuses_taken_and_invalid_names() {
    let mut rig = Rig::new(0, 3);
    rig.with(|v, cx| v.start_rename(cx, 0));
    rig.typed("datei 2");
    rig.key(Keysym::RETURN, Modifiers::NONE);
    assert!(rig.view().renaming(), "a taken name keeps the editor open");
    rig.key(Keysym::END, Modifiers::NONE);
    rig.typed("/");
    rig.key(Keysym::RETURN, Modifiers::NONE);
    assert!(rig.view().renaming());
    rig.key(Keysym::ESCAPE, Modifiers::NONE);
    assert!(!rig.view().renaming());
    assert!(rig.actions().contains(&ActionKind::Cancelled));
    assert_eq!(rig.with(|v, _| v.take_renamed()), None);
}

#[test]
fn a_click_elsewhere_commits_the_rename() {
    let mut rig = Rig::new(1, 2);
    rig.with(|v, cx| v.start_rename(cx, 0));
    rig.key(Keysym::END, Modifiers::NONE);
    rig.typed(" alt");
    rig.click(rig.at(2), Modifiers::NONE);
    let renamed = rig.with(|v, _| v.take_renamed());
    assert_eq!(
        renamed,
        Some((OsString::from("ordner 0"), "ordner 0 alt".to_owned()))
    );
    assert_eq!(rig.selected(), [2]);
}

#[test]
fn the_icon_grid_flows_and_leaves_gaps_free() {
    let mut rig = Rig::new(0, 20);
    rig.with(|v, cx| v.set_mode(cx, ViewMode::Icons));
    let cols = rig.view().grid_cols;
    assert!(cols >= 4, "{cols} columns");
    let cell = rig.view().cell;
    assert_eq!(cell.h % 4.0, 0.0);
    rig.key(Keysym::RIGHT, Modifiers::NONE);
    rig.key(Keysym::RIGHT, Modifiers::NONE);
    assert_eq!(rig.view().model().current(), Some(1));
    rig.key(Keysym::DOWN, Modifiers::NONE);
    assert_eq!(rig.view().model().current(), Some(1 + cols));
    // Between two icons there is room for a band.
    let r = rig.view().item_rect(0);
    let gap = Point::new(r.x + 2.0, r.y + 2.0);
    let off = rig.view().scroller.target();
    assert_eq!(rig.view().item_at(gap, off), None);
    let icon = Point::new(r.x + r.w / 2.0, r.y + ICON_GAP + 8.0);
    assert_eq!(rig.view().item_at(icon, off), Some(0));
}

#[test]
fn ctrl_wheel_asks_for_zoom() {
    let mut rig = Rig::new(0, 2);
    let now = rig.tick();
    let p = rig.at(0);
    rig.app.handle(Event::Modifiers(CTRL), now);
    rig.app.handle(Event::PointerMove(p), now);
    rig.app.handle(
        Event::Scroll {
            pos: p,
            delta: pinkstar_kit::event::ScrollDelta::Lines { x: 0.0, y: -1.0 },
        },
        now,
    );
    assert!(rig.actions().contains(&ActionKind::Menu("zoom-in".into())));
}

/// Press at `from`, move to `to`, release there.
fn sweep(rig: &mut Rig, from: Point, to: Point, mods: Modifiers) {
    let now = rig.tick();
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: MouseButton::Left,
        pressed,
    };
    rig.app.handle(Event::Modifiers(mods), now);
    rig.app.handle(Event::PointerMove(from), now);
    rig.app.handle(button(from, true), now);
    rig.app.handle(Event::PointerMove(to), now);
    rig.app.handle(button(to, false), now);
    rig.app.handle(Event::Modifiers(Modifiers::NONE), now);
    rig.app.render();
}

/// A point of a row beside the name.
fn beside(rig: &Rig, pos: usize) -> Point {
    let (x, w) = rig.view().spans(0.0)[2];
    Point::new(x + w / 2.0, rig.at(pos).y)
}

#[test]
fn a_full_folder_still_has_room_for_a_band() {
    let mut rig = Rig::new(0, 60);
    rig.app.set_native_dnd(true);
    // Beside the name a click selects the row, a drag draws a band.
    rig.click(beside(&rig, 1), Modifiers::NONE);
    assert_eq!(rig.selected(), [1]);
    let (from, to) = (beside(&rig, 2), beside(&rig, 5));
    sweep(&mut rig, from, to, Modifiers::NONE);
    assert_eq!(rig.selected(), [2, 3, 4, 5]);
    assert!(rig.app.take_drag_start().is_none());
    // The strip at the right belongs to no entry.
    let view = rig.view().scroller.view();
    let free = Point::new(view.right() - 10.0, rig.at(3).y);
    rig.click(free, Modifiers::NONE);
    assert!(rig.selected().is_empty());
    let to = rig.at(4);
    sweep(&mut rig, free, to, Modifiers::NONE);
    assert_eq!(rig.selected(), [3, 4]);
    // Scrolled to the end, so does the space below the last row.
    rig.key(Keysym::END, Modifiers::NONE);
    rig.with(|v, cx| v.set_scroll(cx, f32::MAX));
    let below = Point::new(view.x + 60.0, view.bottom() - 6.0);
    let off = rig.view().scroller.target();
    assert_eq!(rig.view().item_at(below, off), None);
}

#[test]
fn ctrl_sweeps_add_to_the_selection() {
    let mut rig = Rig::new(0, 60);
    rig.app.set_native_dnd(true);
    rig.click(rig.at(0), Modifiers::NONE);
    // Even from a name: with Ctrl entries are collected, not dragged.
    let (from, to) = (rig.at(3), rig.at(5));
    sweep(&mut rig, from, to, CTRL);
    assert_eq!(rig.selected(), [0, 3, 4, 5]);
    let (from, to) = (beside(&rig, 7), beside(&rig, 8));
    sweep(&mut rig, from, to, CTRL);
    assert_eq!(rig.selected(), [0, 3, 4, 5, 7, 8]);
    assert!(rig.app.take_drag_start().is_none());
}

#[test]
fn the_whole_selection_is_dragged() {
    let mut rig = Rig::new(0, 8);
    rig.app.set_native_dnd(true);
    rig.click(rig.at(1), Modifiers::NONE);
    rig.click(rig.at(3), CTRL);
    for mods in [Modifiers::NONE, CTRL] {
        let (from, to) = (rig.at(3), rig.at(6));
        let now = rig.tick();
        rig.app.handle(Event::Modifiers(mods), now);
        rig.app.handle(Event::PointerMove(from), now);
        rig.app.handle(
            Event::PointerButton {
                pos: from,
                button: MouseButton::Left,
                pressed: true,
            },
            now,
        );
        rig.app.handle(Event::PointerMove(to), now);
        assert_eq!(rig.selected(), [1, 3]);
        let payload = rig.app.take_drag_start();
        assert_eq!(
            payload.map(|p| p.data.lines().count()),
            Some(2),
            "both files go along"
        );
        rig.app.handle(Event::DragEnd, now);
        rig.app.handle(
            Event::PointerButton {
                pos: to,
                button: MouseButton::Left,
                pressed: false,
            },
            now,
        );
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The rows of a folder: entries, the visible sorted order, the filter and
//! the selection.
//!
//! Entries stay where they were appended; the view works on `order`, a
//! permutation of the visible ones. Batches from the lister are sorted on
//! their own and merged in, so the first rows of a huge folder show at once
//! and the whole folder never needs a full re-sort while it loads. The
//! selection belongs to entries, so it survives re-sorting and filtering.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};

use pinkstar_files::listing::{NamePattern, SortKey, SortSpec};

use crate::entry::Entry;

/// Marks an entry that has no position (filtered out).
const NONE: u32 = u32::MAX;

/// Above this many changed entries a full re-sort beats moving rows one by
/// one.
const RESORT_THRESHOLD: usize = 64;

/// What the quick filter matches.
#[derive(Debug, Clone, Default)]
enum NameFilter {
    #[default]
    All,
    /// Lowercase substring.
    Contains(String),
    Pattern(NamePattern),
}

impl NameFilter {
    fn parse(text: &str) -> Self {
        let text = text.trim();
        if text.is_empty() {
            NameFilter::All
        } else if text.contains(['*', '?', '[']) {
            NameFilter::Pattern(NamePattern::parse(text))
        } else {
            NameFilter::Contains(text.to_lowercase())
        }
    }

    fn matches(&self, name: &str) -> bool {
        match self {
            NameFilter::All => true,
            NameFilter::Contains(s) => name.to_lowercase().contains(s.as_str()),
            NameFilter::Pattern(p) => p.matches(name),
        }
    }
}

/// A condition on the files shown.
pub type Condition = std::rc::Rc<dyn Fn(&Entry) -> bool>;

#[derive(Clone, Default)]
struct Accept(Option<Condition>);

impl std::fmt::Debug for Accept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Accept").field(&self.0.is_some()).finish()
    }
}

/// Totals of the current selection, for the status bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionInfo {
    pub count: usize,
    pub folders: usize,
    /// Bytes of the selected files (folders count nothing).
    pub bytes: u64,
}

#[derive(Debug, Default)]
pub struct DirModel {
    entries: Vec<Entry>,
    order: Vec<u32>,
    pos: Vec<u32>,
    selected: Vec<bool>,
    current: Option<u32>,
    anchor: Option<u32>,
    sort: SortSpec,
    show_hidden: bool,
    filter: NameFilter,
    /// What a file dialog lets through besides folders.
    accept: Accept,
    /// Name to entry, built on the first lookup by name.
    names: Option<HashMap<OsString, u32>>,
    /// Bumped on every change, so views can drop cached row data.
    generation: u64,
}

/// Compares two entries like [`pinkstar_files::listing::sort_files`].
pub fn compare(a: &Entry, b: &Entry, spec: SortSpec) -> Ordering {
    let (da, db) = (spec.dirs_first && a.dir_like, spec.dirs_first && b.dir_like);
    let group = db.cmp(&da);
    if group != Ordering::Equal {
        return group;
    }
    let main = match spec.key {
        SortKey::Name => Ordering::Equal,
        SortKey::Size if da && db => Ordering::Equal,
        SortKey::Size => a.size.cmp(&b.size),
        SortKey::Modified => a.modified.cmp(&b.modified),
        SortKey::Type => a.mime.cmp(&b.mime),
    };
    let ord = main.then_with(|| a.key.cmp(&b.key));
    if spec.descending {
        ord.reverse()
    } else {
        ord
    }
}

impl DirModel {
    pub fn new(sort: SortSpec, show_hidden: bool) -> Self {
        Self {
            sort,
            show_hidden,
            ..Self::default()
        }
    }

    /// Forget all entries, keeping sort and filter.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.pos.clear();
        self.selected.clear();
        self.current = None;
        self.anchor = None;
        self.names = None;
        self.generation += 1;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Visible rows.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// All entries, hidden ones included.
    pub fn total(&self) -> usize {
        self.entries.len()
    }

    /// The entry shown at `pos`.
    pub fn get(&self, pos: usize) -> Option<&Entry> {
        self.order
            .get(pos)
            .and_then(|&i| self.entries.get(i as usize))
    }

    /// Position of the entry with index `idx`, if visible.
    fn position(&self, idx: u32) -> Option<usize> {
        self.pos
            .get(idx as usize)
            .filter(|&&p| p != NONE)
            .map(|&p| p as usize)
    }

    pub fn sort(&self) -> SortSpec {
        self.sort
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    fn visible(&self, e: &Entry) -> bool {
        (self.show_hidden || !e.hidden)
            && self.filter.matches(&e.name)
            && self.accept.0.as_ref().is_none_or(|a| a(e))
    }

    fn cmp_idx(&self, a: u32, b: u32) -> Ordering {
        compare(
            &self.entries[a as usize],
            &self.entries[b as usize],
            self.sort,
        )
    }

    fn reindex(&mut self) {
        self.pos.clear();
        self.pos.resize(self.entries.len(), NONE);
        for (p, &i) in self.order.iter().enumerate() {
            self.pos[i as usize] = p as u32;
        }
        self.generation += 1;
    }

    /// Selected entries that are no longer visible are dropped, so
    /// operations never act on rows the user cannot see.
    fn drop_invisible_selection(&mut self) {
        for (i, s) in self.selected.iter_mut().enumerate() {
            if *s && self.pos[i] == NONE {
                *s = false;
            }
        }
        if self.current.is_some_and(|c| self.pos[c as usize] == NONE) {
            self.current = None;
        }
        if self.anchor.is_some_and(|c| self.pos[c as usize] == NONE) {
            self.anchor = None;
        }
    }

    fn rebuild(&mut self) {
        let mut order: Vec<u32> = (0..self.entries.len() as u32)
            .filter(|&i| self.visible(&self.entries[i as usize]))
            .collect();
        order.sort_unstable_by(|&a, &b| self.cmp_idx(a, b));
        self.order = order;
        self.reindex();
        self.drop_invisible_selection();
    }

    /// Append a batch of new entries and merge them into the order.
    pub fn extend(&mut self, batch: Vec<Entry>) {
        if batch.is_empty() {
            return;
        }
        let start = self.entries.len() as u32;
        if let Some(names) = &mut self.names {
            for (k, e) in batch.iter().enumerate() {
                names.insert(e.os_name_owned(), start + k as u32);
            }
        }
        self.selected
            .resize(self.selected.len() + batch.len(), false);
        self.entries.extend(batch);
        let mut fresh: Vec<u32> = (start..self.entries.len() as u32)
            .filter(|&i| self.visible(&self.entries[i as usize]))
            .collect();
        fresh.sort_unstable_by(|&a, &b| self.cmp_idx(a, b));
        let old = std::mem::take(&mut self.order);
        let mut merged = Vec::with_capacity(old.len() + fresh.len());
        let (mut i, mut j) = (0, 0);
        while i < old.len() && j < fresh.len() {
            if self.cmp_idx(fresh[j], old[i]) == Ordering::Less {
                merged.push(fresh[j]);
                j += 1;
            } else {
                merged.push(old[i]);
                i += 1;
            }
        }
        merged.extend_from_slice(&old[i..]);
        merged.extend_from_slice(&fresh[j..]);
        self.order = merged;
        self.reindex();
    }

    pub fn set_sort(&mut self, sort: SortSpec) {
        if sort == self.sort {
            return;
        }
        self.sort = sort;
        let mut order = std::mem::take(&mut self.order);
        order.sort_unstable_by(|&a, &b| self.cmp_idx(a, b));
        self.order = order;
        self.reindex();
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        if show != self.show_hidden {
            self.show_hidden = show;
            self.rebuild();
        }
    }

    /// Show only names containing `text` (case-insensitive) or matching it
    /// as a glob pattern.
    pub fn set_filter(&mut self, text: &str) {
        self.filter = NameFilter::parse(text);
        self.rebuild();
    }

    /// Show only entries `accept` lets through; `None` shows all.
    pub fn set_accept(&mut self, accept: Option<Condition>) {
        self.accept = Accept(accept);
        self.rebuild();
    }

    pub fn filtered(&self) -> bool {
        !matches!(self.filter, NameFilter::All)
    }

    fn names(&mut self) -> &mut HashMap<OsString, u32> {
        let entries = &self.entries;
        self.names.get_or_insert_with(|| {
            entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.os_name_owned(), i as u32))
                .collect()
        })
    }

    /// Position of the visible entry called `name`.
    pub fn find(&mut self, name: &OsStr) -> Option<usize> {
        let idx = *self.names().get(name)?;
        self.position(idx)
    }

    /// Insert new entries and replace those whose name already exists;
    /// selection and focus of replaced entries stay.
    pub fn upsert(&mut self, batch: Vec<Entry>) {
        let mut fresh = Vec::new();
        let mut moved = Vec::new();
        for e in batch {
            let existing = self.names().get(e.os_name()).copied();
            match existing {
                Some(idx) => {
                    self.entries[idx as usize] = e;
                    moved.push(idx);
                }
                None => fresh.push(e),
            }
        }
        if !moved.is_empty() {
            if moved.len() > RESORT_THRESHOLD {
                self.rebuild();
            } else {
                for idx in moved {
                    self.reposition(idx);
                }
                self.reindex();
                self.drop_invisible_selection();
            }
        }
        self.extend(fresh);
    }

    /// Take an entry out of the order and put it back where it belongs now.
    fn reposition(&mut self, idx: u32) {
        if let Some(p) = self.order.iter().position(|&i| i == idx) {
            self.order.remove(p);
        }
        if !self.visible(&self.entries[idx as usize]) {
            return;
        }
        let at = self
            .order
            .partition_point(|&o| self.cmp_idx(o, idx) == Ordering::Less);
        self.order.insert(at, idx);
    }

    /// Remove entries by name; returns how many existed.
    pub fn remove_names(&mut self, names: &[OsString]) -> usize {
        let mut gone = vec![false; self.entries.len()];
        let mut count = 0;
        for n in names {
            if let Some(&idx) = self.names().get(n.as_os_str()) {
                if !gone[idx as usize] {
                    gone[idx as usize] = true;
                    count += 1;
                }
            }
        }
        if count == 0 {
            return 0;
        }
        let mut remap = vec![NONE; self.entries.len()];
        let mut next = 0u32;
        for (i, g) in gone.iter().enumerate() {
            if !g {
                remap[i] = next;
                next += 1;
            }
        }
        let mut k = 0;
        self.entries.retain(|_| {
            k += 1;
            !gone[k - 1]
        });
        let mut k = 0;
        self.selected.retain(|_| {
            k += 1;
            !gone[k - 1]
        });
        self.order = self
            .order
            .iter()
            .map(|&i| remap[i as usize])
            .filter(|&i| i != NONE)
            .collect();
        let map =
            |o: Option<u32>| o.and_then(|i| (remap[i as usize] != NONE).then(|| remap[i as usize]));
        self.current = map(self.current);
        self.anchor = map(self.anchor);
        self.names = None;
        self.reindex();
        count
    }

    // --- selection -------------------------------------------------------

    pub fn is_selected(&self, pos: usize) -> bool {
        self.order
            .get(pos)
            .is_some_and(|&i| self.selected[i as usize])
    }

    /// Position of the focused row.
    pub fn current(&self) -> Option<usize> {
        self.current.and_then(|c| self.position(c))
    }

    pub fn set_current(&mut self, pos: Option<usize>) {
        self.current = pos.and_then(|p| self.order.get(p).copied());
        if self.anchor.is_none() {
            self.anchor = self.current;
        }
        self.generation += 1;
    }

    fn anchor_pos(&self) -> Option<usize> {
        self.anchor.and_then(|a| self.position(a))
    }

    pub fn clear_selection(&mut self) {
        self.selected.iter_mut().for_each(|s| *s = false);
        self.generation += 1;
    }

    /// Select only the row at `pos` and make it current and the anchor.
    pub fn select_only(&mut self, pos: usize) {
        self.clear_selection();
        if let Some(&i) = self.order.get(pos) {
            self.selected[i as usize] = true;
            self.current = Some(i);
            self.anchor = Some(i);
        }
    }

    /// Ctrl+click: flip one row and move the anchor there.
    pub fn toggle(&mut self, pos: usize) {
        if let Some(&i) = self.order.get(pos) {
            self.selected[i as usize] = !self.selected[i as usize];
            self.current = Some(i);
            self.anchor = Some(i);
            self.generation += 1;
        }
    }

    /// Shift+click: select from the anchor to `pos`; `keep` (Ctrl held)
    /// adds the range to the selection instead of replacing it.
    pub fn extend_to(&mut self, pos: usize, keep: bool) {
        let Some(&target) = self.order.get(pos) else {
            return;
        };
        let anchor = self.anchor_pos().unwrap_or(pos);
        if !keep {
            self.clear_selection();
        }
        let (a, b) = if anchor <= pos {
            (anchor, pos)
        } else {
            (pos, anchor)
        };
        for p in a..=b {
            let i = self.order[p] as usize;
            self.selected[i] = true;
        }
        if self.anchor.is_none() {
            self.anchor = Some(target);
        }
        self.current = Some(target);
        self.generation += 1;
    }

    pub fn select_all(&mut self) {
        for &i in &self.order {
            self.selected[i as usize] = true;
        }
        self.generation += 1;
    }

    pub fn invert_selection(&mut self) {
        for &i in &self.order {
            self.selected[i as usize] = !self.selected[i as usize];
        }
        self.generation += 1;
    }

    /// Replace the selection by `positions` (rubber band), optionally
    /// toggling them against `base` (Ctrl held during the sweep).
    pub fn set_selection(&mut self, positions: &[usize], base: Option<&[bool]>) {
        match base {
            Some(b) if b.len() == self.selected.len() => self.selected.copy_from_slice(b),
            _ => self.clear_selection(),
        }
        for &p in positions {
            if let Some(&i) = self.order.get(p) {
                let toggled = base.is_some();
                let s = &mut self.selected[i as usize];
                *s = if toggled { !*s } else { true };
            }
        }
        self.generation += 1;
    }

    /// The raw selection flags, to restore after a sweep.
    pub fn selection_snapshot(&self) -> Vec<bool> {
        self.selected.clone()
    }

    /// Select the visible entries with these names; the first becomes
    /// current. Returns the position of the first one found.
    pub fn select_names(&mut self, names: &[OsString]) -> Option<usize> {
        self.clear_selection();
        let mut first = None;
        for n in names {
            if let Some(p) = self.find(n) {
                let i = self.order[p];
                self.selected[i as usize] = true;
                if first.is_none_or(|f| p < f) {
                    first = Some(p);
                }
            }
        }
        if let Some(p) = first {
            self.current = Some(self.order[p]);
            self.anchor = self.current;
        }
        first
    }

    /// Positions of the selected rows, in view order.
    pub fn selected_positions(&self) -> Vec<usize> {
        self.order
            .iter()
            .enumerate()
            .filter(|(_, &i)| self.selected[i as usize])
            .map(|(p, _)| p)
            .collect()
    }

    pub fn selected_entries(&self) -> Vec<&Entry> {
        self.order
            .iter()
            .filter(|&&i| self.selected[i as usize])
            .map(|&i| &self.entries[i as usize])
            .collect()
    }

    pub fn selected_names(&self) -> Vec<OsString> {
        self.selected_entries()
            .into_iter()
            .map(Entry::os_name_owned)
            .collect()
    }

    pub fn selection_info(&self) -> SelectionInfo {
        let mut info = SelectionInfo::default();
        for e in self.selected_entries() {
            info.count += 1;
            if e.dir_like {
                info.folders += 1;
            } else {
                info.bytes += e.size;
            }
        }
        info
    }

    /// Next visible row after `from` (wrapping) whose name starts with
    /// `prefix`, case-insensitively, for type-ahead find.
    pub fn find_prefix(&self, prefix: &str, from: usize) -> Option<usize> {
        let prefix = prefix.to_lowercase();
        let n = self.order.len();
        (0..n).map(|k| (from + k) % n).find(|&p| {
            self.get(p)
                .is_some_and(|e| e.name.to_lowercase().starts_with(&prefix))
        })
    }

    /// All visible entries in view order.
    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.order.iter().map(|&i| &self.entries[i as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::Interner;
    use pinkstar_files::listing::{sort_files, DirLister};
    use pinkstar_files::{FileKind, InfoOptions, OwnerCache};
    use pinkstar_xdg::mime::MimeDb;
    use std::sync::Arc;
    use std::time::{Duration, UNIX_EPOCH};

    fn entry(name: &str, dir: bool, size: u64, secs: u64) -> Entry {
        Entry {
            name: name.into(),
            raw: None,
            key: pinkstar_files::listing::NaturalKey::new(name),
            mime: Arc::from(if dir { "inode/directory" } else { "text/plain" }),
            size,
            modified: Some(UNIX_EPOCH + Duration::from_secs(secs)),
            mode: 0o644,
            uid: 0,
            kind: if dir {
                FileKind::Directory
            } else {
                FileKind::File
            },
            dir_like: dir,
            hidden: name.starts_with('.'),
            symlink: false,
            broken: false,
            path: None,
            trash: None,
        }
    }

    fn names(m: &DirModel) -> Vec<String> {
        m.iter().map(|e| e.name.to_string()).collect()
    }

    fn sample() -> Vec<Entry> {
        vec![
            entry("b10.txt", false, 30, 3),
            entry("Bilder", true, 0, 1),
            entry("b2.txt", false, 10, 5),
            entry(".hidden", false, 1, 1),
            entry("a.txt", false, 20, 4),
            entry("Archiv", true, 0, 9),
        ]
    }

    #[test]
    fn batches_merge_in_sort_order() {
        let mut m = DirModel::new(SortSpec::default(), false);
        let mut all = sample();
        let second = all.split_off(3);
        m.extend(all);
        m.extend(second);
        assert_eq!(
            names(&m),
            ["Archiv", "Bilder", "a.txt", "b2.txt", "b10.txt"]
        );
        assert_eq!(m.total(), 6);
        m.set_show_hidden(true);
        assert_eq!(m.len(), 6);
        assert_eq!(m.get(2).map(|e| &*e.name), Some(".hidden"));
    }

    #[test]
    fn sorting_by_size_date_and_descending() {
        let mut m = DirModel::new(SortSpec::default(), false);
        m.extend(sample());
        m.set_sort(SortSpec {
            key: SortKey::Size,
            descending: false,
            dirs_first: true,
        });
        assert_eq!(
            names(&m),
            ["Archiv", "Bilder", "b2.txt", "a.txt", "b10.txt"]
        );
        m.set_sort(SortSpec {
            key: SortKey::Modified,
            descending: true,
            dirs_first: true,
        });
        assert_eq!(
            names(&m),
            ["Archiv", "Bilder", "b2.txt", "a.txt", "b10.txt"]
        );
        m.set_sort(SortSpec {
            key: SortKey::Name,
            descending: true,
            dirs_first: false,
        });
        // Digits sort before letters, so "b10" comes before "Bilder".
        assert_eq!(
            names(&m),
            ["Bilder", "b10.txt", "b2.txt", "Archiv", "a.txt"]
        );
    }

    #[test]
    fn order_matches_the_library_sort() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        for (i, n) in [
            "z1",
            "Z2",
            "a10",
            "a9",
            "Ä",
            "file 2.txt",
            "file 10.txt",
            "_x",
        ]
        .iter()
        .enumerate()
        {
            std::fs::write(dir.path().join(n), vec![b'x'; i * 7 % 5])
                .unwrap_or_else(|e| panic!("{e}"));
        }
        for d in ["Ordner 3", "ordner 20"] {
            std::fs::create_dir(dir.path().join(d)).unwrap_or_else(|e| panic!("{e}"));
        }
        let db = Arc::new(MimeDb::load_from_dirs(&[]));
        let infos: Vec<_> =
            DirLister::open(dir.path(), db, OwnerCache::new(), InfoOptions::default())
                .unwrap_or_else(|e| panic!("{e}"))
                .filter_map(Result::ok)
                .collect();
        for key in [
            SortKey::Name,
            SortKey::Size,
            SortKey::Modified,
            SortKey::Type,
        ] {
            for descending in [false, true] {
                let spec = SortSpec {
                    key,
                    descending,
                    dirs_first: true,
                };
                let mut expected = infos.clone();
                sort_files(&mut expected, spec);
                let mut m = DirModel::new(spec, true);
                let mut interner = Interner::default();
                // Feed in two batches to exercise the merge.
                let mut batch: Vec<Entry> = infos
                    .iter()
                    .cloned()
                    .map(|i| Entry::from_info(i, &mut interner, false))
                    .collect();
                let rest = batch.split_off(4);
                m.extend(batch);
                m.extend(rest);
                let want: Vec<String> = expected.iter().map(|f| f.display_name.clone()).collect();
                assert_eq!(names(&m), want, "{spec:?}");
            }
        }
    }

    #[test]
    fn filter_and_hidden_drop_selection() {
        let mut m = DirModel::new(SortSpec::default(), true);
        m.extend(sample());
        m.select_all();
        assert_eq!(m.selection_info().count, 6);
        m.set_show_hidden(false);
        assert_eq!(m.selection_info().count, 5);
        m.set_filter("B");
        assert_eq!(names(&m), ["Bilder", "b2.txt", "b10.txt"]);
        assert!(m.filtered());
        assert_eq!(m.selection_info().count, 3);
        m.set_filter("*.txt");
        assert_eq!(names(&m), ["a.txt", "b2.txt", "b10.txt"]);
        m.set_filter("");
        assert_eq!(m.len(), 5);
    }

    #[test]
    fn clicks_and_ranges_select() {
        let mut m = DirModel::new(SortSpec::default(), false);
        m.extend(sample());
        m.select_only(1);
        m.extend_to(3, false);
        assert_eq!(m.selected_positions(), [1, 2, 3]);
        m.toggle(2);
        assert_eq!(m.selected_positions(), [1, 3]);
        // The anchor moved to 2 with the toggle.
        m.extend_to(4, true);
        assert_eq!(m.selected_positions(), [1, 2, 3, 4]);
        m.extend_to(0, false);
        assert_eq!(m.selected_positions(), [0, 1, 2]);
        assert_eq!(m.current(), Some(0));
        m.invert_selection();
        assert_eq!(m.selected_positions(), [3, 4]);
        let info = m.selection_info();
        assert_eq!((info.count, info.folders, info.bytes), (2, 0, 40));
    }

    #[test]
    fn rubber_band_toggles_against_a_snapshot() {
        let mut m = DirModel::new(SortSpec::default(), false);
        m.extend(sample());
        m.select_only(0);
        let base = m.selection_snapshot();
        m.set_selection(&[0, 1], Some(&base));
        assert_eq!(m.selected_positions(), [1]);
        m.set_selection(&[2, 3], None);
        assert_eq!(m.selected_positions(), [2, 3]);
    }

    #[test]
    fn selection_follows_entries_through_resorts() {
        let mut m = DirModel::new(SortSpec::default(), false);
        m.extend(sample());
        let p = m.find(OsStr::new("a.txt")).unwrap_or(usize::MAX);
        m.select_only(p);
        m.set_sort(SortSpec {
            key: SortKey::Size,
            descending: true,
            dirs_first: false,
        });
        assert_eq!(m.selected_names(), [OsString::from("a.txt")]);
        assert_eq!(
            m.current().and_then(|c| m.get(c)).map(|e| &*e.name),
            Some("a.txt")
        );
    }

    #[test]
    fn upsert_replaces_and_moves() {
        let mut m = DirModel::new(
            SortSpec {
                key: SortKey::Size,
                descending: false,
                dirs_first: true,
            },
            false,
        );
        m.extend(sample());
        let p = m.find(OsStr::new("b2.txt")).unwrap_or(usize::MAX);
        m.select_only(p);
        m.upsert(vec![
            entry("b2.txt", false, 99, 5),
            entry("neu.txt", false, 15, 1),
        ]);
        assert_eq!(
            names(&m),
            ["Archiv", "Bilder", "neu.txt", "a.txt", "b10.txt", "b2.txt"]
        );
        assert_eq!(m.selected_names(), [OsString::from("b2.txt")]);
        assert_eq!(m.get(5).map(|e| e.size), Some(99));
    }

    #[test]
    fn removal_keeps_the_rest_consistent() {
        let mut m = DirModel::new(SortSpec::default(), false);
        m.extend(sample());
        m.select_names(&[OsString::from("b2.txt"), OsString::from("a.txt")]);
        let removed = m.remove_names(&[OsString::from("a.txt"), OsString::from("fehlt")]);
        assert_eq!(removed, 1);
        assert_eq!(names(&m), ["Archiv", "Bilder", "b2.txt", "b10.txt"]);
        assert_eq!(m.selected_names(), [OsString::from("b2.txt")]);
        assert_eq!(m.total(), 5);
        // Lookups still work after the compaction.
        assert_eq!(m.find(OsStr::new("b10.txt")), Some(3));
        m.extend(vec![entry("c.txt", false, 1, 1)]);
        assert_eq!(m.find(OsStr::new("c.txt")), Some(4));
    }

    #[test]
    fn select_names_focuses_the_first_row() {
        let mut m = DirModel::new(SortSpec::default(), false);
        m.extend(sample());
        let first = m.select_names(&[OsString::from("b10.txt"), OsString::from("Bilder")]);
        assert_eq!(first, Some(1));
        assert_eq!(m.current(), Some(1));
        assert_eq!(m.selection_info().count, 2);
    }

    #[test]
    fn type_ahead_wraps_around() {
        let mut m = DirModel::new(SortSpec::default(), false);
        m.extend(sample());
        assert_eq!(m.find_prefix("b", 0), Some(1));
        assert_eq!(m.find_prefix("b", 2), Some(3));
        assert_eq!(m.find_prefix("ar", 3), Some(0));
        assert_eq!(m.find_prefix("q", 0), None);
    }

    #[test]
    fn a_hundred_thousand_rows_load_in_batches() {
        let mut m = DirModel::new(SortSpec::default(), false);
        let mut n = 0;
        for size in [256usize, 4096, 32_768, 62_880] {
            let batch: Vec<Entry> = (n..n + size)
                .map(|i| entry(&format!("datei {i}.txt"), false, i as u64, 0))
                .collect();
            n += size;
            m.extend(batch);
        }
        assert_eq!(m.len(), 100_000);
        assert_eq!(m.get(0).map(|e| &*e.name), Some("datei 0.txt"));
        assert_eq!(m.get(99_999).map(|e| &*e.name), Some("datei 99999.txt"));
    }
}

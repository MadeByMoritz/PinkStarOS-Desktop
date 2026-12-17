// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What was copied. It lives in memory only: passwords and letters that
//! went through the clipboard have no business on a disk.

use std::sync::Arc;
use std::time::SystemTime;

/// Entries kept, besides those that were pinned.
const MOST: usize = 30;
/// Bytes of one entry and of all together.
pub const LARGEST: usize = 24 << 20;
const TOGETHER: usize = 96 << 20;

/// Names one and the same text goes by.
const TEXTS: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];
/// Other forms worth keeping.
const FORMS: [&str; 6] = [
    "text/html",
    "image/png",
    "image/jpeg",
    "text/uri-list",
    "x-special/gnome-copied-files",
    "application/x-kde-cutselection",
];
/// Password managers mark what is not to be remembered.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Marks what is offered by this program.
pub const OWN: &str = "application/x-orbit-clipboard";

/// Which of the forms on offer to read.
pub fn wanted(offered: &[String]) -> Vec<String> {
    let has = |m: &str| offered.iter().any(|o| o == m);
    let text = TEXTS.into_iter().find(|m| has(m));
    text.into_iter()
        .chain(FORMS.into_iter().filter(|m| has(m)))
        .map(str::to_owned)
        .collect()
}

pub fn is_secret(offered: &[String]) -> bool {
    offered.iter().any(|o| o == SECRET)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Text(String),
    Picture,
    /// Names of files, without their folders.
    Files(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u64,
    pub parts: Vec<(String, Arc<[u8]>)>,
    pub at: SystemTime,
    pub pinned: bool,
}

impl Entry {
    fn part(&self, mime: &str) -> Option<&[u8]> {
        self.parts
            .iter()
            .find(|(m, _)| m == mime)
            .map(|(_, d)| d.as_ref())
    }

    fn text(&self) -> Option<String> {
        let data = TEXTS.into_iter().find_map(|m| self.part(m))?;
        Some(String::from_utf8_lossy(data).into_owned())
    }

    pub fn picture(&self) -> Option<&[u8]> {
        self.part("image/png").or_else(|| self.part("image/jpeg"))
    }

    pub fn kind(&self) -> Kind {
        if let Some(list) = self.part("text/uri-list") {
            let list = String::from_utf8_lossy(list);
            let names: Vec<String> = list
                .lines()
                .filter(|l| l.starts_with("file:"))
                .filter_map(|l| orbit_xdg::uri::uri_to_path(l.trim()))
                .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
                .collect();
            if !names.is_empty() {
                return Kind::Files(names);
            }
        }
        match self.text().filter(|t| !t.trim().is_empty()) {
            // Browsers send the address along with a picture.
            Some(_) if self.picture().is_some() => Kind::Picture,
            Some(text) => Kind::Text(text),
            None => Kind::Picture,
        }
    }

    /// All names under which the content is offered.
    pub fn offers(&self) -> Vec<String> {
        let text = self.parts.iter().any(|(m, _)| TEXTS.contains(&m.as_str()));
        let mut out: Vec<String> = Vec::new();
        if text {
            out.extend(TEXTS.map(str::to_owned));
        }
        out.extend(
            self.parts
                .iter()
                .map(|(m, _)| m.clone())
                .filter(|m| !TEXTS.contains(&m.as_str())),
        );
        out.push(OWN.to_owned());
        out
    }

    /// The content under one of these names.
    pub fn content(&self, mime: &str) -> Option<Arc<[u8]>> {
        let same = |m: &str| m == mime || (TEXTS.contains(&m) && TEXTS.contains(&mime));
        self.parts
            .iter()
            .find(|(m, _)| same(m))
            .map(|(_, d)| Arc::clone(d))
    }

    fn size(&self) -> usize {
        self.parts.iter().map(|(_, d)| d.len()).sum()
    }
}

/// Newest first; pinned ones stay.
#[derive(Debug, Default)]
pub struct Store {
    entries: Vec<Entry>,
    next: u64,
}

impl Store {
    /// Remembers a copy; the same content moves to the front instead.
    /// Returns its id, `None` if there is nothing in it.
    pub fn add(&mut self, parts: Vec<(String, Arc<[u8]>)>, history: bool) -> Option<u64> {
        let parts: Vec<_> = parts.into_iter().filter(|(_, d)| !d.is_empty()).collect();
        if parts.is_empty() {
            return None;
        }
        self.next += 1;
        let mut entry = Entry {
            id: self.next,
            parts,
            at: SystemTime::now(),
            pinned: false,
        };
        if entry.size() > LARGEST {
            return None;
        }
        if let Some(i) = self.entries.iter().position(|e| e.parts == entry.parts) {
            let old = self.entries.remove(i);
            entry.pinned = old.pinned;
        }
        let id = entry.id;
        if !history {
            self.entries.clear();
        }
        self.entries.insert(0, entry);
        self.trim();
        Some(id)
    }

    fn trim(&mut self) {
        let (mut count, mut size) = (0, 0);
        self.entries.retain(|e| {
            count += usize::from(!e.pinned);
            size += e.size();
            e.pinned || count == 1 || (count <= MOST && size <= TOGETHER)
        });
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    pub fn pin(&mut self, id: u64) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.pinned = !e.pinned;
        }
    }

    /// Keeps only the last copy.
    pub fn forget_history(&mut self) {
        self.entries.sort_by_key(|e| std::cmp::Reverse(e.at));
        self.entries.truncate(1);
    }

    /// Forgets all but what was pinned.
    pub fn clear(&mut self) {
        self.entries.retain(|e| e.pinned);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(mime: &str, data: &str) -> (String, Arc<[u8]>) {
        (mime.to_owned(), Arc::from(data.as_bytes()))
    }

    fn texts(s: &Store) -> Vec<Kind> {
        s.entries().iter().map(Entry::kind).collect()
    }

    #[test]
    fn the_same_text_is_there_once() {
        let mut s = Store::default();
        for t in ["a", "b", "a"] {
            s.add(vec![part("text/plain", t)], true);
        }
        assert_eq!(texts(&s), [Kind::Text("a".into()), Kind::Text("b".into())]);
        assert_eq!(s.add(vec![part("text/plain", "")], true), None);
    }

    #[test]
    fn old_ones_go_and_pinned_ones_stay() {
        let mut s = Store::default();
        let first = s.add(vec![part("text/plain", "first")], true);
        s.pin(first.unwrap_or_default());
        for i in 0..MOST + 10 {
            s.add(vec![part("text/plain", &format!("{i}"))], true);
        }
        assert_eq!(s.entries().len(), MOST + 1);
        assert!(s.entries().iter().any(|e| Some(e.id) == first));
        s.clear();
        assert_eq!(texts(&s), [Kind::Text("first".into())]);
        // Without a history only the last one is kept.
        s.add(vec![part("text/plain", "x")], false);
        s.add(vec![part("text/plain", "y")], false);
        assert_eq!(texts(&s), [Kind::Text("y".into())]);
    }

    #[test]
    fn forms_are_chosen_and_offered() {
        let offered = |list: &[&str]| list.iter().map(|m| (*m).to_owned()).collect::<Vec<_>>();
        let list = offered(&["TEXT", "text/plain", "text/html", "chromium/x-web"]);
        assert_eq!(wanted(&list), ["text/plain", "text/html"]);
        assert!(is_secret(&offered(&["text/plain", SECRET])));
        let mut s = Store::default();
        s.add(vec![part("text/plain", "hallo")], true);
        let e = &s.entries()[0];
        assert!(e.offers().iter().any(|m| m == "UTF8_STRING"));
        assert_eq!(e.content("STRING").as_deref(), Some(&b"hallo"[..]));
        assert_eq!(e.content("text/html"), None);
    }

    #[test]
    fn files_are_named() {
        let mut s = Store::default();
        let list = "file:///home/u/Gr%C3%BC%C3%9Fe.txt\r\nfile:///tmp/b\r\n";
        s.add(
            vec![part("text/plain", "x"), part("text/uri-list", list)],
            true,
        );
        assert_eq!(
            texts(&s),
            [Kind::Files(vec!["Grüße.txt".into(), "b".into()])]
        );
    }
}

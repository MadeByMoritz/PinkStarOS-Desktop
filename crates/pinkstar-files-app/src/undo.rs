// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Undo and redo of file operations.
//!
//! Every finished operation leaves a record of what it changed. Undoing
//! performs the opposite and yields the record of that, which goes onto
//! the other stack; so redo is just undoing an undo. Deleting is never
//! part of it: copies and new files go to the trash, nothing is lost.

use std::fs;
use std::path::{Path, PathBuf};

use pinkstar_files::jobs::{self, ErrorAnswer, JobError, JobHandler, Resolution};
use pinkstar_files::trash::{Trash, TrashItem};
use pinkstar_files::CancelToken;

use crate::errors;

/// Records kept per stack; older ones fall off.
const LIMIT: usize = 50;

/// How files came to exist, for the menu label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Copied,
    New,
    Restored,
}

/// What an operation changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    /// Pairs of where files were and where they are now.
    Moved(Vec<(PathBuf, PathBuf)>),
    Created {
        paths: Vec<PathBuf>,
        origin: Origin,
    },
    Trashed(Vec<TrashItem>),
}

impl Op {
    /// The noun for "Rückgängig: …" in the menu.
    pub fn label(&self) -> &'static str {
        match self {
            Op::Renamed { .. } => "Umbenennen",
            Op::Moved(_) => "Verschieben",
            Op::Created {
                origin: Origin::Copied,
                ..
            } => "Kopieren",
            Op::Created {
                origin: Origin::New,
                ..
            } => "Neu erstellen",
            Op::Created {
                origin: Origin::Restored,
                ..
            } => "Wiederherstellen",
            Op::Trashed(_) => "In den Papierkorb verschieben",
        }
    }

    /// Paths that exist after the opposite was done, to select them.
    pub fn result_paths(&self) -> Vec<PathBuf> {
        match self {
            Op::Renamed { to, .. } => vec![to.clone()],
            Op::Moved(pairs) => pairs.iter().map(|(_, now)| now.clone()).collect(),
            Op::Created { paths, .. } => paths.clone(),
            Op::Trashed(_) => Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<Op>,
    redo: Vec<Op>,
}

impl UndoStack {
    /// A new operation; whatever was undone before cannot be redone now.
    pub fn record(&mut self, op: Op) {
        self.redo.clear();
        push_limited(&mut self.undo, op);
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.last().map(Op::label)
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo.last().map(Op::label)
    }

    pub fn take_undo(&mut self) -> Option<Op> {
        self.undo.pop()
    }

    pub fn take_redo(&mut self) -> Option<Op> {
        self.redo.pop()
    }

    /// The record of an undo, so redo can revert it.
    pub fn push_undone(&mut self, op: Op) {
        push_limited(&mut self.redo, op);
    }

    /// The record of a redo, so it can be undone again.
    pub fn push_redone(&mut self, op: Op) {
        push_limited(&mut self.undo, op);
    }
}

fn push_limited(stack: &mut Vec<Op>, op: Op) {
    if stack.len() >= LIMIT {
        stack.remove(0);
    }
    stack.push(op);
}

/// Stops a move at the first error instead of asking.
struct Strict;

impl JobHandler for Strict {
    fn conflict(&mut self, _c: &jobs::Conflict) -> jobs::ConflictAnswer {
        jobs::ConflictAnswer {
            resolution: Resolution::Cancel,
            apply_to_all: true,
        }
    }

    fn error(&mut self, _e: &JobError) -> ErrorAnswer {
        ErrorAnswer::Abort
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Do the opposite of `op`. Returns the record of what was done, or why
/// nothing could be done. Partial results count: what worked is returned,
/// the rest is reported only when nothing worked.
pub fn revert(op: Op, trash: &Trash) -> Result<Op, String> {
    match op {
        Op::Renamed { from, to } => {
            if exists(&from) {
                return Err(format!("„{}“ gibt es inzwischen wieder.", name_of(&from)));
            }
            fs::rename(&to, &from).map_err(|e| errors::io_text(&e))?;
            Ok(Op::Renamed { from: to, to: from })
        }
        Op::Moved(pairs) => {
            let mut done = Vec::new();
            let mut first_error = None;
            for (before, now) in pairs.into_iter().rev() {
                if exists(&before) {
                    first_error.get_or_insert_with(|| {
                        format!("„{}“ gibt es am alten Ort schon wieder.", name_of(&before))
                    });
                    continue;
                }
                let report = jobs::move_as(&now, &before, &CancelToken::new(), &mut Strict);
                match report.errors.first() {
                    Some(e) => {
                        first_error.get_or_insert_with(|| errors::io_text(&e.error));
                    }
                    None if report.cancelled => {}
                    None => done.push((now, before)),
                }
            }
            finish(done, first_error).map(Op::Moved)
        }
        Op::Created { paths, .. } => {
            let mut items = Vec::new();
            let mut first_error = None;
            for p in paths {
                match trash.trash(&p) {
                    Ok(item) => items.push(item),
                    Err(e) => {
                        first_error.get_or_insert_with(|| errors::trash_text(&e));
                    }
                }
            }
            finish(items, first_error).map(Op::Trashed)
        }
        Op::Trashed(items) => {
            let mut paths = Vec::new();
            let mut first_error = None;
            for item in items {
                // Something new took the old place: keep both, never replace.
                match trash.restore(&item, |_| Resolution::KeepBoth) {
                    Ok(Some(p)) => paths.push(p),
                    Ok(None) => {}
                    Err(e) => {
                        first_error.get_or_insert_with(|| errors::trash_text(&e));
                    }
                }
            }
            finish(paths, first_error).map(|paths| Op::Created {
                paths,
                origin: Origin::Restored,
            })
        }
    }
}

fn finish<T>(done: Vec<T>, error: Option<String>) -> Result<Vec<T>, String> {
    match error {
        Some(e) if done.is_empty() => Err(e),
        _ => Ok(done),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Trash) {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let trash = Trash::with_home(dir.path().join("trash")).with_topdirs(Vec::new());
        (dir, trash)
    }

    fn write(p: &Path) {
        fs::write(p, b"x").unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn rename_goes_back_and_forth() {
        let (dir, trash) = setup();
        let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        write(&b);
        let mut stack = UndoStack::default();
        stack.record(Op::Renamed {
            from: a.clone(),
            to: b.clone(),
        });
        assert_eq!(stack.undo_label(), Some("Umbenennen"));
        let op = stack.take_undo().unwrap_or_else(|| panic!("empty"));
        let inverse = revert(op, &trash).unwrap_or_else(|e| panic!("{e}"));
        assert!(exists(&a) && !exists(&b));
        stack.push_undone(inverse);
        let op = stack.take_redo().unwrap_or_else(|| panic!("empty"));
        let again = revert(op, &trash).unwrap_or_else(|e| panic!("{e}"));
        assert!(exists(&b) && !exists(&a));
        assert_eq!(again.result_paths(), [b]);
    }

    #[test]
    fn rename_refuses_to_overwrite() {
        let (dir, trash) = setup();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        write(&a);
        write(&b);
        assert!(revert(
            Op::Renamed {
                from: a,
                to: b.clone()
            },
            &trash
        )
        .is_err());
        assert!(exists(&b));
    }

    #[test]
    fn moves_return_to_their_place() {
        let (dir, trash) = setup();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap_or_else(|e| panic!("{e}"));
        let (before, now) = (dir.path().join("f"), sub.join("f"));
        write(&now);
        let inverse = revert(Op::Moved(vec![(before.clone(), now.clone())]), &trash)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(exists(&before) && !exists(&now));
        assert_eq!(inverse, Op::Moved(vec![(now, before)]));
    }

    #[test]
    fn copies_go_to_the_trash_and_come_back() {
        let (dir, trash) = setup();
        let copy = dir.path().join("Kopie.txt");
        write(&copy);
        let op = Op::Created {
            paths: vec![copy.clone()],
            origin: Origin::Copied,
        };
        assert_eq!(op.label(), "Kopieren");
        let trashed = revert(op, &trash).unwrap_or_else(|e| panic!("{e}"));
        assert!(!exists(&copy));
        assert!(matches!(&trashed, Op::Trashed(items) if items.len() == 1));
        let restored = revert(trashed, &trash).unwrap_or_else(|e| panic!("{e}"));
        assert!(exists(&copy));
        assert_eq!(restored.label(), "Wiederherstellen");
    }

    #[test]
    fn new_records_drop_the_redo_side_and_stay_bounded() {
        let mut stack = UndoStack::default();
        for i in 0..(LIMIT + 5) {
            stack.record(Op::Created {
                paths: vec![PathBuf::from(format!("/x/{i}"))],
                origin: Origin::New,
            });
        }
        assert_eq!(stack.undo.len(), LIMIT);
        stack.push_undone(Op::Moved(Vec::new()));
        assert_eq!(stack.redo_label(), Some("Verschieben"));
        stack.record(Op::Moved(Vec::new()));
        assert_eq!(stack.redo_label(), None);
    }
}

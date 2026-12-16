// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! File operations on worker threads. Each one reports progress to the
//! window, asks it about conflicts and errors and waits for the answer,
//! and ends with what it created and how to undo it.

use crate::text;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use pinkstar_files::jobs::{
    self, Conflict, ConflictAnswer, ErrorAnswer, JobError, JobHandler, JobReport, Phase, Progress,
    Resolution,
};
use pinkstar_files::trash::{Trash, TrashItem};
use pinkstar_files::CancelToken;

use crate::text::errors;
use crate::undo::{self, Op, Origin};

#[derive(Debug, Clone)]
pub enum Kind {
    Copy {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Move {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Trash(Vec<PathBuf>),
    /// Permanently, without the trash.
    Delete(Vec<PathBuf>),
    Restore(Vec<TrashItem>),
    /// Selected items of the trash, permanently.
    Purge(Vec<TrashItem>),
    EmptyTrash,
    Undo(Op),
    Redo(Op),
}

impl Kind {
    /// Title of the progress window.
    pub fn title(&self) -> &'static str {
        match self {
            Kind::Copy { .. } => text::op_copy(),
            Kind::Move { .. } => text::op_move(),
            Kind::Trash(_) => text::op_trash(),
            Kind::Delete(_) | Kind::Purge(_) => text::op_delete(),
            Kind::Restore(_) => text::op_restore(),
            Kind::EmptyTrash => text::op_empty_trash(),
            Kind::Undo(_) => text::op_undo(),
            Kind::Redo(_) => text::op_redo(),
        }
    }
}

/// Where the record of a finished job goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    /// A new operation for the undo stack.
    New,
    /// The result of an undo, for the redo stack.
    Undone,
    /// The result of a redo, back onto the undo stack.
    Redone,
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// Files that exist now because of the job, to select them.
    pub created: Vec<PathBuf>,
    /// Texts of the errors that were skipped.
    pub errors: Vec<String>,
    pub cancelled: bool,
    pub record: Option<(Op, Record)>,
}

#[derive(Debug)]
pub enum JobMsg {
    Progress {
        id: u64,
        progress: Progress,
    },
    Conflict {
        id: u64,
        conflict: Conflict,
        reply: mpsc::Sender<ConflictAnswer>,
    },
    Error {
        id: u64,
        path: PathBuf,
        text: String,
        reply: mpsc::Sender<ErrorAnswer>,
    },
    Done {
        id: u64,
        outcome: Outcome,
    },
}

impl JobMsg {
    pub fn id(&self) -> u64 {
        match self {
            JobMsg::Progress { id, .. }
            | JobMsg::Conflict { id, .. }
            | JobMsg::Error { id, .. }
            | JobMsg::Done { id, .. } => *id,
        }
    }
}

/// Talks to the window for a running job.
struct Asker<'a> {
    id: u64,
    sink: &'a dyn Fn(JobMsg) -> bool,
    /// Something was replaced: the job cannot be undone.
    overwrote: bool,
}

impl JobHandler for Asker<'_> {
    fn progress(&mut self, progress: &Progress) {
        (self.sink)(JobMsg::Progress {
            id: self.id,
            progress: progress.clone(),
        });
    }

    fn conflict(&mut self, conflict: &Conflict) -> ConflictAnswer {
        let (reply, answer) = mpsc::channel();
        let asked = (self.sink)(JobMsg::Conflict {
            id: self.id,
            conflict: conflict.clone(),
            reply,
        });
        // A window that is gone cannot answer: stop instead of guessing.
        let a = match answer.recv() {
            Ok(a) if asked => a,
            _ => ConflictAnswer {
                resolution: Resolution::Cancel,
                apply_to_all: true,
            },
        };
        if a.resolution == Resolution::Overwrite {
            self.overwrote = true;
        }
        a
    }

    fn error(&mut self, error: &JobError) -> ErrorAnswer {
        let (reply, answer) = mpsc::channel();
        let asked = (self.sink)(JobMsg::Error {
            id: self.id,
            path: error.path.clone(),
            text: errors::io_text(&error.error),
            reply,
        });
        match answer.recv() {
            Ok(a) if asked => a,
            _ => ErrorAnswer::Abort,
        }
    }
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Pairs the sources of a move with what it created. The job keeps the
/// order and leaves out skipped sources; a source renamed by "keep both"
/// is gone from its old place, a skipped one is still there.
pub fn pair_moves(sources: &[PathBuf], created: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    let mut rest = created.iter().peekable();
    for s in sources {
        let Some(c) = rest.peek() else {
            break;
        };
        if s.file_name() == c.file_name() || !exists(s) {
            out.push((s.clone(), (*c).clone()));
            rest.next();
        }
    }
    out
}

fn report_errors(report: &JobReport) -> Vec<String> {
    report
        .errors
        .iter()
        .map(|e| format!("{}: {}", display_name(&e.path), errors::io_text(&e.error)))
        .collect()
}

/// The last component, for messages.
pub fn display_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn step(id: u64, sink: &dyn Fn(JobMsg) -> bool, done: u64, total: u64, current: Option<&Path>) {
    sink(JobMsg::Progress {
        id,
        progress: Progress {
            phase: if done < total {
                Phase::Working
            } else {
                Phase::Finished
            },
            total_bytes: 0,
            done_bytes: 0,
            total_files: total,
            done_files: done,
            current: current.map(Path::to_path_buf),
            bytes_per_sec: 0.0,
        },
    });
}

/// Runs a job to its end.
pub fn run(
    id: u64,
    kind: Kind,
    trash: &Trash,
    cancel: &CancelToken,
    sink: &dyn Fn(JobMsg) -> bool,
) -> Outcome {
    let mut asker = Asker {
        id,
        sink,
        overwrote: false,
    };
    match kind {
        Kind::Copy { sources, dest } => {
            let report = jobs::copy(&sources, &dest, cancel, &mut asker);
            let record = (!asker.overwrote && !report.created.is_empty()).then(|| {
                (
                    Op::Created {
                        paths: report.created.clone(),
                        origin: Origin::Copied,
                    },
                    Record::New,
                )
            });
            Outcome {
                errors: report_errors(&report),
                cancelled: report.cancelled,
                created: report.created,
                record,
            }
        }
        Kind::Move { sources, dest } => {
            let report = jobs::move_to(&sources, &dest, cancel, &mut asker);
            let pairs = pair_moves(&sources, &report.created);
            let record =
                (!asker.overwrote && !pairs.is_empty()).then_some((Op::Moved(pairs), Record::New));
            Outcome {
                errors: report_errors(&report),
                cancelled: report.cancelled,
                created: report.created,
                record,
            }
        }
        Kind::Trash(paths) => {
            let mut items = Vec::new();
            let mut out = Outcome::default();
            let total = paths.len() as u64;
            for (i, p) in paths.iter().enumerate() {
                if cancel.is_cancelled() {
                    out.cancelled = true;
                    break;
                }
                step(id, sink, i as u64, total, Some(p));
                match trash.trash(p) {
                    Ok(item) => items.push(item),
                    Err(e) => {
                        out.errors
                            .push(format!("{}: {}", display_name(p), errors::trash_text(&e)))
                    }
                }
            }
            if !items.is_empty() {
                out.record = Some((Op::Trashed(items), Record::New));
            }
            out
        }
        Kind::Delete(paths) => {
            let report = jobs::delete(&paths, cancel, &mut asker);
            Outcome {
                errors: report_errors(&report),
                cancelled: report.cancelled,
                ..Outcome::default()
            }
        }
        Kind::Restore(items) => {
            let mut out = Outcome::default();
            let total = items.len() as u64;
            for (i, item) in items.iter().enumerate() {
                if cancel.is_cancelled() {
                    out.cancelled = true;
                    break;
                }
                step(id, sink, i as u64, total, Some(&item.original_path));
                let mut stop = false;
                let result = trash.restore(item, |dst| {
                    let a = asker.conflict(&Conflict {
                        source: item.file_path(),
                        target: dst.to_path_buf(),
                        source_is_dir: item.is_dir,
                        target_is_dir: fs::metadata(dst).is_ok_and(|m| m.is_dir()),
                    });
                    stop = a.resolution == Resolution::Cancel;
                    a.resolution
                });
                match result {
                    Ok(Some(p)) => out.created.push(p),
                    Ok(None) => {}
                    Err(e) => {
                        out.errors
                            .push(format!("{}: {}", item.name(), errors::trash_text(&e)))
                    }
                }
                if stop {
                    out.cancelled = true;
                    break;
                }
            }
            if !asker.overwrote && !out.created.is_empty() {
                out.record = Some((
                    Op::Created {
                        paths: out.created.clone(),
                        origin: Origin::Restored,
                    },
                    Record::New,
                ));
            }
            out
        }
        Kind::Purge(items) => {
            let mut out = Outcome::default();
            let total = items.len() as u64;
            for (i, item) in items.iter().enumerate() {
                if cancel.is_cancelled() {
                    out.cancelled = true;
                    break;
                }
                step(id, sink, i as u64, total, Some(&item.original_path));
                if let Err(e) = trash.purge(item) {
                    out.errors
                        .push(format!("{}: {}", item.name(), errors::io_text(&e)));
                }
            }
            out
        }
        Kind::EmptyTrash => {
            let mut out = Outcome::default();
            if let Err(e) = trash.empty(cancel) {
                out.errors.push(errors::io_text(&e));
            }
            out.cancelled = cancel.is_cancelled();
            out
        }
        Kind::Undo(op) => revert(op, trash, Record::Undone),
        Kind::Redo(op) => revert(op, trash, Record::Redone),
    }
}

fn revert(op: Op, trash: &Trash, record: Record) -> Outcome {
    match undo::revert(op, trash) {
        Ok(done) => Outcome {
            created: done.result_paths(),
            record: Some((done, record)),
            ..Outcome::default()
        },
        Err(e) => Outcome {
            errors: vec![e],
            ..Outcome::default()
        },
    }
}

/// Runs a job on a thread of its own; the last message is always
/// [`JobMsg::Done`].
pub fn spawn(
    id: u64,
    kind: Kind,
    trash: Trash,
    cancel: CancelToken,
    sink: impl Fn(JobMsg) -> bool + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("pinkstar-files-job".into())
        .spawn(move || {
            let outcome = run(id, kind, &trash, &cancel, &sink);
            sink(JobMsg::Done { id, outcome });
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn setup() -> (tempfile::TempDir, Trash) {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let trash = Trash::with_home(dir.path().join("trash")).with_topdirs(Vec::new());
        (dir, trash)
    }

    fn write(p: &Path) {
        fs::write(p, b"inhalt").unwrap_or_else(|e| panic!("{e}"));
    }

    /// Answers every question with `resolution` and keeps the messages.
    fn answering(resolution: Resolution) -> (Arc<Mutex<Vec<String>>>, impl Fn(JobMsg) -> bool) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        let sink = move |m: JobMsg| {
            let what = match m {
                JobMsg::Progress { .. } => "progress",
                JobMsg::Conflict { reply, .. } => {
                    reply
                        .send(ConflictAnswer {
                            resolution,
                            apply_to_all: false,
                        })
                        .ok();
                    "conflict"
                }
                JobMsg::Error { reply, .. } => {
                    reply.send(ErrorAnswer::Skip).ok();
                    "error"
                }
                JobMsg::Done { .. } => "done",
            };
            l.lock().map(|mut v| v.push(what.to_owned())).ok();
            true
        };
        (log, sink)
    }

    #[test]
    fn copy_records_the_copies() {
        let (dir, trash) = setup();
        let (src, dst) = (dir.path().join("a.txt"), dir.path().join("ziel"));
        write(&src);
        fs::create_dir(&dst).unwrap_or_else(|e| panic!("{e}"));
        let (_, sink) = answering(Resolution::Skip);
        let out = run(
            1,
            Kind::Copy {
                sources: vec![src.clone()],
                dest: dst.clone(),
            },
            &trash,
            &CancelToken::new(),
            &sink,
        );
        assert_eq!(out.created, vec![dst.join("a.txt")]);
        assert!(matches!(
            out.record,
            Some((
                Op::Created {
                    origin: Origin::Copied,
                    ..
                },
                Record::New
            ))
        ));
        assert!(out.errors.is_empty() && !out.cancelled);
    }

    #[test]
    fn replacing_cannot_be_undone() {
        let (dir, trash) = setup();
        let (src, dst) = (dir.path().join("a.txt"), dir.path().join("ziel"));
        write(&src);
        fs::create_dir(&dst).unwrap_or_else(|e| panic!("{e}"));
        write(&dst.join("a.txt"));
        let (log, sink) = answering(Resolution::Overwrite);
        let out = run(
            1,
            Kind::Copy {
                sources: vec![src],
                dest: dst,
            },
            &trash,
            &CancelToken::new(),
            &sink,
        );
        assert!(log.lock().is_ok_and(|v| v.iter().any(|m| m == "conflict")));
        assert!(out.record.is_none());
    }

    #[test]
    fn move_pairs_survive_keep_both() {
        let (dir, trash) = setup();
        let dst = dir.path().join("ziel");
        fs::create_dir(&dst).unwrap_or_else(|e| panic!("{e}"));
        let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        write(&a);
        write(&b);
        write(&dst.join("a.txt"));
        let (_, sink) = answering(Resolution::KeepBoth);
        let out = run(
            1,
            Kind::Move {
                sources: vec![a.clone(), b.clone()],
                dest: dst.clone(),
            },
            &trash,
            &CancelToken::new(),
            &sink,
        );
        let Some((Op::Moved(pairs), Record::New)) = out.record else {
            panic!("no move record: {:?}", out.record);
        };
        assert_eq!(
            pairs,
            vec![(a, dst.join("a (2).txt")), (b, dst.join("b.txt"))]
        );
    }

    #[test]
    fn skipped_sources_are_not_paired() {
        let (dir, _) = setup();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        write(&a);
        let created = vec![dir.path().join("ziel/b")];
        assert_eq!(
            pair_moves(&[a, b.clone()], &created),
            vec![(b, created[0].clone())]
        );
    }

    #[test]
    fn trash_then_undo_restores() {
        let (dir, trash) = setup();
        let f = dir.path().join("weg.txt");
        write(&f);
        let (_, sink) = answering(Resolution::Skip);
        let out = run(
            1,
            Kind::Trash(vec![f.clone()]),
            &trash,
            &CancelToken::new(),
            &sink,
        );
        assert!(!f.exists());
        let Some((op, Record::New)) = out.record else {
            panic!("no trash record");
        };
        let back = run(2, Kind::Undo(op), &trash, &CancelToken::new(), &sink);
        assert!(f.exists());
        assert_eq!(back.created, vec![f]);
        assert!(matches!(back.record, Some((_, Record::Undone))));
    }

    #[test]
    fn restore_asks_about_a_taken_place() {
        let (dir, trash) = setup();
        let f = dir.path().join("doppelt.txt");
        write(&f);
        let item = trash.trash(&f).unwrap_or_else(|e| panic!("{e:?}"));
        write(&f);
        let (log, sink) = answering(Resolution::KeepBoth);
        let out = run(
            1,
            Kind::Restore(vec![item]),
            &trash,
            &CancelToken::new(),
            &sink,
        );
        assert_eq!(out.created, vec![dir.path().join("doppelt (2).txt")]);
        assert!(log
            .lock()
            .is_ok_and(|v| v.iter().filter(|m| *m == "conflict").count() == 1));
    }

    #[test]
    fn a_gone_window_cancels_questions() {
        let (dir, trash) = setup();
        let (src, dst) = (dir.path().join("a.txt"), dir.path().join("ziel"));
        write(&src);
        fs::create_dir(&dst).unwrap_or_else(|e| panic!("{e}"));
        write(&dst.join("a.txt"));
        let out = run(
            1,
            Kind::Copy {
                sources: vec![src],
                dest: dst,
            },
            &trash,
            &CancelToken::new(),
            &|_| false,
        );
        assert!(out.cancelled);
    }

    #[test]
    fn spawn_ends_with_done() {
        let (dir, trash) = setup();
        let f = dir.path().join("x");
        write(&f);
        let (tx, rx) = mpsc::channel();
        spawn(
            9,
            Kind::Delete(vec![f.clone()]),
            trash,
            CancelToken::new(),
            move |m| tx.send(m).is_ok(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let last = rx.iter().last();
        assert!(matches!(last, Some(JobMsg::Done { id: 9, .. })));
        assert!(!f.exists());
    }
}

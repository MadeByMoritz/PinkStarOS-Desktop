// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! File operations as cancellable jobs with progress, conflict questions
//! and per-file error handling.
//!
//! A job runs synchronously in the caller's worker thread. It talks to the
//! UI through a [`JobHandler`]: progress reports, questions about name
//! conflicts and about errors. The UI cancels through a [`CancelToken`].

mod copy;
mod delete;
mod simple;

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use copy::{copy, move_as, move_to};
pub use delete::delete;
pub(crate) use delete::remove_tree;
pub use simple::{create_dir, create_file, create_symlink, rename, unique_name};

use crate::cancel::CancelToken;

/// Phase of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Counting files and bytes.
    Scanning,
    /// Doing the actual work.
    Working,
    /// Done (sent once at the end).
    Finished,
}

/// A progress snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    /// Current phase.
    pub phase: Phase,
    /// Bytes to process (known after scanning).
    pub total_bytes: u64,
    /// Bytes processed so far.
    pub done_bytes: u64,
    /// Files (and folders and links) to process.
    pub total_files: u64,
    /// Files processed so far.
    pub done_files: u64,
    /// The file being processed.
    pub current: Option<PathBuf>,
    /// Average throughput of the working phase in bytes per second.
    pub bytes_per_sec: f64,
}

/// What kind of name conflict occurred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The file being copied or moved.
    pub source: PathBuf,
    /// The existing file at the destination.
    pub target: PathBuf,
    /// Whether the source is a folder.
    pub source_is_dir: bool,
    /// Whether the existing target is a folder.
    pub target_is_dir: bool,
}

/// How to resolve a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Replace the target. Folder onto folder merges the contents, asking
    /// again for conflicts inside.
    Overwrite,
    /// Leave the target alone and skip this source.
    Skip,
    /// Keep both: the source gets a new name like `name (2).ext`.
    KeepBoth,
    /// Stop the whole job.
    Cancel,
}

/// Answer to a conflict question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictAnswer {
    /// The decision.
    pub resolution: Resolution,
    /// Apply it to all further conflicts of this job without asking.
    pub apply_to_all: bool,
}

/// A failed operation on one file.
#[derive(Debug)]
pub struct JobError {
    /// The file concerned.
    pub path: PathBuf,
    /// What was attempted, e.g. "copy" or "delete".
    pub action: &'static str,
    /// The OS error.
    pub error: io::Error,
}

/// Answer to an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorAnswer {
    /// Try the same operation again.
    Retry,
    /// Record the error and continue with the next file.
    Skip,
    /// Like `Skip`, and skip all further errors without asking.
    SkipAll,
    /// Stop the job.
    Abort,
}

/// Callbacks from a running job. All methods have defaults so simple
/// callers implement only what they need.
pub trait JobHandler {
    /// Called with progress, at most about every 50 ms and at file
    /// boundaries.
    fn progress(&mut self, _progress: &Progress) {}

    /// Called when the target exists. Default: skip.
    fn conflict(&mut self, _conflict: &Conflict) -> ConflictAnswer {
        ConflictAnswer {
            resolution: Resolution::Skip,
            apply_to_all: false,
        }
    }

    /// Called when an operation failed. Default: skip the file.
    fn error(&mut self, _error: &JobError) -> ErrorAnswer {
        ErrorAnswer::Skip
    }
}

/// A handler that answers every conflict the same way and skips errors.
#[derive(Debug, Clone, Copy)]
pub struct FixedHandler(pub Resolution);

impl JobHandler for FixedHandler {
    fn conflict(&mut self, _c: &Conflict) -> ConflictAnswer {
        ConflictAnswer {
            resolution: self.0,
            apply_to_all: true,
        }
    }
}

/// Outcome of a job.
#[derive(Debug, Default)]
pub struct JobReport {
    /// Files (and folders, links) completed.
    pub done_files: u64,
    /// Bytes copied (zero for renames).
    pub done_bytes: u64,
    /// Sources or targets skipped because of a conflict answer.
    pub skipped: Vec<PathBuf>,
    /// Errors that were skipped.
    pub errors: Vec<JobError>,
    /// The job ended early (cancel token, `Cancel` or `Abort` answer).
    pub cancelled: bool,
    /// The top-level results at the destination, e.g. to select them.
    pub created: Vec<PathBuf>,
}

/// Shared state of a running job.
pub(crate) struct Ctx<'a> {
    pub(crate) cancel: &'a CancelToken,
    pub(crate) handler: &'a mut dyn JobHandler,
    pub(crate) progress: Progress,
    pub(crate) report: JobReport,
    conflict_all: Option<Resolution>,
    skip_all_errors: bool,
    started: Instant,
    last_emit: Option<Instant>,
}

/// Why an operation did not complete.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The whole job ends.
    Cancelled,
    /// This file was skipped (error or conflict); continue.
    Skipped,
}

pub(crate) type Step<T> = Result<T, Stop>;

impl<'a> Ctx<'a> {
    pub(crate) fn new(cancel: &'a CancelToken, handler: &'a mut dyn JobHandler) -> Self {
        Self {
            cancel,
            handler,
            progress: Progress {
                phase: Phase::Scanning,
                total_bytes: 0,
                done_bytes: 0,
                total_files: 0,
                done_files: 0,
                current: None,
                bytes_per_sec: 0.0,
            },
            report: JobReport::default(),
            conflict_all: None,
            skip_all_errors: false,
            started: Instant::now(),
            last_emit: None,
        }
    }

    pub(crate) fn check_cancel(&mut self) -> Step<()> {
        if self.cancel.is_cancelled() {
            self.report.cancelled = true;
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(crate) fn start_working(&mut self) {
        self.progress.phase = Phase::Working;
        self.started = Instant::now();
        self.emit(true);
    }

    /// Sends progress, throttled unless `force`.
    pub(crate) fn emit(&mut self, force: bool) {
        let now = Instant::now();
        if !force
            && self
                .last_emit
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(50))
        {
            return;
        }
        self.last_emit = Some(now);
        let secs = now.duration_since(self.started).as_secs_f64();
        self.progress.bytes_per_sec = if secs > 0.0 {
            self.progress.done_bytes as f64 / secs
        } else {
            0.0
        };
        let p = self.progress.clone();
        self.handler.progress(&p);
    }

    pub(crate) fn set_current(&mut self, path: &Path) {
        self.progress.current = Some(path.to_path_buf());
        self.emit(false);
    }

    pub(crate) fn add_bytes(&mut self, n: u64) {
        self.progress.done_bytes += n;
        self.report.done_bytes += n;
        self.emit(false);
    }

    pub(crate) fn file_done(&mut self) {
        self.progress.done_files += 1;
        self.report.done_files += 1;
        self.emit(false);
    }

    /// Counts a skipped subtree as processed so the progress bar still
    /// reaches the end.
    pub(crate) fn skip_counts(&mut self, files: u64, bytes: u64) {
        self.progress.done_files += files;
        self.progress.done_bytes += bytes;
    }

    pub(crate) fn finish(mut self) -> JobReport {
        self.progress.phase = Phase::Finished;
        self.progress.current = None;
        self.emit(true);
        self.report
    }

    /// Reports a failed operation to the handler. `Ok(())` means "retry".
    pub(crate) fn ask_error(
        &mut self,
        path: &Path,
        action: &'static str,
        error: io::Error,
    ) -> Step<()> {
        let err = JobError {
            path: path.to_path_buf(),
            action,
            error,
        };
        let answer = if self.skip_all_errors {
            ErrorAnswer::Skip
        } else {
            self.handler.error(&err)
        };
        match answer {
            ErrorAnswer::Retry => Ok(()),
            ErrorAnswer::Skip => {
                self.report.errors.push(err);
                Err(Stop::Skipped)
            }
            ErrorAnswer::SkipAll => {
                self.skip_all_errors = true;
                self.report.errors.push(err);
                Err(Stop::Skipped)
            }
            ErrorAnswer::Abort => {
                self.report.errors.push(err);
                self.report.cancelled = true;
                Err(Stop::Cancelled)
            }
        }
    }

    /// Runs `op`, asking the handler on failure. Retry repeats it.
    pub(crate) fn attempt<T>(
        &mut self,
        path: &Path,
        action: &'static str,
        mut op: impl FnMut() -> io::Result<T>,
    ) -> Step<T> {
        loop {
            self.check_cancel()?;
            match op() {
                Ok(v) => return Ok(v),
                Err(error) => self.ask_error(path, action, error)?,
            }
        }
    }

    /// Asks about a conflict, honouring an earlier "apply to all".
    pub(crate) fn resolve(&mut self, conflict: &Conflict) -> Step<Resolution> {
        let r = match self.conflict_all {
            Some(r) => r,
            None => {
                let a = self.handler.conflict(conflict);
                if a.apply_to_all {
                    self.conflict_all = Some(a.resolution);
                }
                a.resolution
            }
        };
        if r == Resolution::Cancel {
            self.report.cancelled = true;
            return Err(Stop::Cancelled);
        }
        Ok(r)
    }
}

/// Counts files and bytes below `path` without following symlinks.
/// Cancellable; unreadable parts are simply not counted.
pub(crate) fn scan(path: &Path, ctx: &mut Ctx<'_>) -> Step<(u64, u64)> {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        ctx.check_cancel()?;
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        files += 1;
        if meta.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        } else if meta.is_file() {
            bytes += meta.len();
        }
        if files.is_multiple_of(1024) {
            ctx.progress.total_files = files;
            ctx.progress.total_bytes = bytes;
            ctx.emit(false);
        }
    }
    Ok((files, bytes))
}

/// True if `inner` is `outer` or inside it (by path components, after
/// resolving both to absolute canonical forms where possible).
pub(crate) fn is_within(inner: &Path, outer: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(inner).starts_with(canon(outer))
}

#[cfg(test)]
mod tests;

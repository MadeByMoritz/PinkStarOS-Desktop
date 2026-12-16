// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Running file operations: one window lists them with progress, speed
//! and time left; conflicts and errors ask in windows of their own; a
//! finished job selects what it made and goes onto the undo stack.

use crate::text;
use std::path::Path;
use std::time::{Duration, Instant};

use pinkstar_files::jobs::{Phase, Progress};
use pinkstar_files::CancelToken;
use pinkstar_kit::geom::Size;
use pinkstar_kit::wayland::{Repeat, Runtime, Window, WindowDesc};
use pinkstar_kit::widgets::{Label, ProgressBar};
use pinkstar_kit::{ActionKind, WidgetId};

use super::dlg::DlgKind;
use super::{with, Files};
use crate::ops::{self, display_name, JobMsg, Kind, Outcome, Record};
use crate::text::format;
use crate::ui::dialogs::{self, JobRow, Side};

/// Jobs quicker than this never show the progress window.
const SHOW_AFTER: Duration = Duration::from_millis(400);
/// Labels are rewritten at most this often.
const LABEL_EVERY: Duration = Duration::from_millis(200);
const ROW_H: f32 = 96.0;

pub struct JobState {
    pub id: u64,
    pub title: &'static str,
    pub cancel: CancelToken,
    pub started: Instant,
    pub progress: Option<Progress>,
    pub row: Option<(WidgetId, JobRow)>,
    pub shown_at: Option<Instant>,
}

pub struct ProgressWin {
    pub win: Window,
    pub root: WidgetId,
}

/// "3,2 MB von 40 MB · 5,1 MB/s · noch 7 s", or files for jobs that do
/// not count bytes.
pub fn detail(p: &Progress) -> String {
    if p.phase == Phase::Scanning {
        return text::counted(p.total_files as usize);
    }
    let mut s = if p.total_bytes > 0 {
        text::of(format::size(p.done_bytes), format::size(p.total_bytes))
    } else {
        text::of(p.done_files, format::objects(p.total_files as usize))
    };
    if p.bytes_per_sec > 1.0 && p.total_bytes > 0 {
        s.push_str(&text::per_second(format::size(p.bytes_per_sec as u64)));
        let left = p.total_bytes.saturating_sub(p.done_bytes) as f64 / p.bytes_per_sec;
        s.push_str(&format!(" · {}", format::remaining(left.ceil() as u64)));
    }
    s
}

/// Share done, if known.
pub fn fraction(p: &Progress) -> Option<f64> {
    match p.phase {
        Phase::Scanning => None,
        Phase::Finished => Some(1.0),
        Phase::Working if p.total_bytes > 0 => Some(p.done_bytes as f64 / p.total_bytes as f64),
        Phase::Working if p.total_files > 0 => Some(p.done_files as f64 / p.total_files as f64),
        Phase::Working => None,
    }
}

fn side_of(p: &Path, files: &Files) -> Side {
    let meta = std::fs::metadata(p).ok();
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let mime = match &meta {
        Some(m) => files
            .sources
            .db
            .guess_path(p, m, pinkstar_xdg::GuessMode::NameOnly),
        None => "application/octet-stream".to_owned(),
    };
    let what = files.deps.describe.borrow_mut().describe(&mime).to_string();
    let icon = files
        .deps
        .icons
        .borrow_mut()
        .for_mime(&std::sync::Arc::from(mime.as_str()), &mut |_| true)
        .to_string();
    Side {
        icon,
        what,
        size: meta.as_ref().map_or_else(String::new, |m| {
            if is_dir {
                text::folder().into()
            } else {
                format::size(m.len())
            }
        }),
        modified: meta
            .and_then(|m| m.modified().ok())
            .and_then(format::local)
            .map_or_else(
                || text::unknown_date().to_owned(),
                |t| format::date_full(&t),
            ),
    }
}

impl Files {
    pub(crate) fn spawn_job(&mut self, rt: &mut Runtime, kind: Kind) {
        let Some(tx) = self.job_tx.clone() else {
            return;
        };
        let id = self.next_id();
        let cancel = CancelToken::new();
        self.jobs.push(JobState {
            id,
            title: kind.title(),
            cancel: cancel.clone(),
            started: Instant::now(),
            progress: None,
            row: None,
            shown_at: None,
        });
        if let Err(e) = ops::spawn(id, kind, self.trash.clone(), cancel, move |m| tx.send(m)) {
            self.jobs.retain(|j| j.id != id);
            self.message(rt, "dialog-error", text::err_job_start(), &e.to_string());
            return;
        }
        // A job that waits for an answer is not at work: its progress
        // window would only cover the question. The window comes once the
        // job has been running undisturbed for a while.
        let weak = self.weak();
        let mut asked = false;
        let _ = rt.add_timer(SHOW_AFTER, move |rt| {
            let mut again = false;
            with(&weak, |f| {
                if !f.jobs.iter().any(|j| j.id == id && j.row.is_none()) {
                    return;
                }
                if f.asking() {
                    asked = true;
                    again = true;
                } else if asked {
                    asked = false;
                    again = true;
                } else {
                    f.show_job(rt, id);
                }
            });
            if again {
                Repeat::After(SHOW_AFTER)
            } else {
                Repeat::Stop
            }
        });
    }

    /// Whether a job waits for the user to settle a conflict or an error.
    fn asking(&self) -> bool {
        self.dialogs
            .iter()
            .any(|d| matches!(d.kind, DlgKind::Conflict { .. } | DlgKind::JobError { .. }))
    }

    /// Add the row of job `id` to the progress window, opening it.
    fn show_job(&mut self, rt: &mut Runtime, id: u64) {
        if self.jobs.iter().any(|j| j.id == id && j.row.is_some()) {
            return;
        }
        if self.progress.is_none() {
            let desc = WindowDesc::toplevel(
                text::jobs_title(),
                super::APP_ID,
                Size::new(520.0, ROW_H + 24.0),
            );
            let mut root = None;
            let win = match rt.open_window(desc, |app| root = Some(dialogs::progress_root(app))) {
                Ok(w) => w,
                Err(e) => {
                    tracing::error!("progress window not opened: {e}");
                    return;
                }
            };
            let Some(root) = root else {
                return;
            };
            let weak = self.weak();
            rt.on_action(win, move |rt, a| {
                with(&weak, |f| {
                    if a.kind == ActionKind::Clicked {
                        f.cancel_job_by_button(a.source);
                    }
                    let _ = rt;
                });
            });
            let weak = self.weak();
            rt.on_close(win, move |rt| {
                // Closing the list cancels nothing; it shows up again with
                // the next job.
                with(&weak, |f| {
                    f.progress = None;
                    for j in &mut f.jobs {
                        j.row = None;
                    }
                    rt.close_window(win);
                });
            });
            self.progress = Some(ProgressWin { win, root });
        }
        let Some(pw) = self.progress.as_ref().map(|p| (p.win, p.root)) else {
            return;
        };
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        if let Some(app) = rt.ui(pw.0) {
            job.row = Some(dialogs::job_row(app, pw.1, job.title));
            job.shown_at = Some(Instant::now());
        }
        let rows = self.jobs.iter().filter(|j| j.row.is_some()).count();
        rt.resize(pw.0, Size::new(520.0, ROW_H * rows as f32 + 24.0));
        self.paint_job(rt, id);
    }

    fn cancel_job_by_button(&mut self, src: WidgetId) {
        if let Some(j) = self
            .jobs
            .iter()
            .find(|j| j.row.is_some_and(|(_, r)| r.cancel == src))
        {
            j.cancel.cancel();
        }
    }

    fn paint_job(&mut self, rt: &mut Runtime, id: u64) {
        let Some(pw) = self.progress.as_ref().map(|p| p.win) else {
            return;
        };
        let Some(job) = self.jobs.iter().find(|j| j.id == id) else {
            return;
        };
        let (Some((_, row)), Some(p)) = (job.row, job.progress.clone()) else {
            return;
        };
        let current = p.current.as_deref().map(display_name).unwrap_or_default();
        let text = detail(&p);
        let frac = fraction(&p);
        if let Some(app) = rt.ui(pw) {
            app.with_widget::<Label, _>(row.current, |l, cx| l.set_text(cx, &current));
            app.with_widget::<Label, _>(row.detail, |l, cx| l.set_text(cx, &text));
            app.with_widget::<ProgressBar, _>(row.bar, |b, cx| b.set_value(cx, frac));
        }
    }

    pub(crate) fn on_job(&mut self, rt: &mut Runtime, msg: JobMsg) {
        match msg {
            JobMsg::Progress { id, progress } => {
                let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
                    return;
                };
                let due = job
                    .progress
                    .as_ref()
                    .is_none_or(|_| job.shown_at.is_some_and(|t| t.elapsed() >= LABEL_EVERY));
                job.progress = Some(progress);
                if due {
                    if let Some(t) = &mut job.shown_at {
                        *t = Instant::now();
                    }
                    self.paint_job(rt, id);
                }
            }
            JobMsg::Conflict {
                conflict, reply, ..
            } => {
                let name = display_name(&conflict.target);
                let new = side_of(&conflict.source, self);
                let old = side_of(&conflict.target, self);
                let folders = conflict.source_is_dir && conflict.target_is_dir;
                self.open_dialog(
                    rt,
                    text::conflict_title(),
                    Size::new(540.0, 360.0),
                    move |app| dialogs::conflict(app, &name, folders, &new, &old),
                    DlgKind::Conflict { reply },
                );
            }
            JobMsg::Error {
                id,
                path,
                text,
                reply,
            } => {
                let title = self
                    .jobs
                    .iter()
                    .find(|j| j.id == id)
                    .map_or(text::job_fallback(), |j| j.title);
                let name = display_name(&path);
                self.open_dialog(
                    rt,
                    text::error_title(),
                    Size::new(520.0, 200.0),
                    move |app| dialogs::job_error(app, title, &name, &text),
                    DlgKind::JobError { reply },
                );
            }
            JobMsg::Done { id, outcome } => self.job_done(rt, id, outcome),
        }
    }

    fn job_done(&mut self, rt: &mut Runtime, id: u64, outcome: Outcome) {
        let Some(i) = self.jobs.iter().position(|j| j.id == id) else {
            return;
        };
        let job = self.jobs.remove(i);
        if let (Some((row, _)), Some(pw)) = (job.row, &self.progress) {
            let win = pw.win;
            if let Some(app) = rt.ui(win) {
                app.remove(row);
            }
            let rows = self.jobs.iter().filter(|j| j.row.is_some()).count();
            if rows == 0 {
                self.progress = None;
                rt.close_window(win);
            } else {
                rt.resize(win, Size::new(520.0, ROW_H * rows as f32 + 24.0));
            }
        }
        if let Some((op, record)) = outcome.record {
            match record {
                Record::New => self.undo.record(op),
                Record::Undone => self.undo.push_undone(op),
                Record::Redone => self.undo.push_redone(op),
            }
        }
        // Select what was made in every tab that shows its folder.
        if let Some(dir) = outcome.created.first().and_then(|p| p.parent()) {
            let names: Vec<_> = outcome
                .created
                .iter()
                .filter(|p| p.parent() == Some(dir))
                .filter_map(|p| p.file_name().map(|n| n.to_os_string()))
                .collect();
            for wi in 0..self.wins.len() {
                let shows = self.wins[wi].tabs.current().location.dir() == Some(dir);
                if shows {
                    self.wins[wi].tabs.current_mut().select = names.clone();
                }
            }
            let dir = dir.to_path_buf();
            self.touch(rt, &dir, names);
        }
        if !outcome.errors.is_empty() && !outcome.cancelled {
            let shown: Vec<String> = outcome.errors.iter().take(12).cloned().collect();
            let mut text = shown.join("\n");
            if outcome.errors.len() > shown.len() {
                text.push_str(&text::and_more(outcome.errors.len() - shown.len()));
            }
            self.message(rt, "dialog-error", &text::job_incomplete(job.title), &text);
        }
        // The trash of a drive, or the first one at all, may be new; nobody
        // watched it while this ran.
        self.watch_trash();
        self.reload_where(rt, |l| l.is_trash());
        let was_full = self.trash_full;
        self.trash_full = !self.trash.is_empty();
        for wi in 0..self.wins.len() {
            self.wins[wi].menus = None;
            self.update_menus(rt, wi);
            self.mark_cut(rt, wi);
            if was_full != self.trash_full {
                // The sidebar shows the trash full or empty.
                self.refresh_sidebar(rt, wi);
            }
        }
        if self.wins.is_empty() && self.jobs.is_empty() && self.dialogs.is_empty() {
            rt.quit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(phase: Phase, done: u64, total: u64, speed: f64) -> Progress {
        Progress {
            phase,
            total_bytes: total,
            done_bytes: done,
            total_files: 3,
            done_files: 1,
            current: None,
            bytes_per_sec: speed,
        }
    }

    #[test]
    fn details_show_bytes_speed_and_time_left() {
        let p = progress(Phase::Working, 1_000_000, 3_000_000, 1_000_000.0);
        let d = detail(&p);
        assert!(d.contains(" von "), "{d}");
        assert!(d.contains("/s"), "{d}");
        assert_eq!(fraction(&p), Some(1.0 / 3.0));
        let files = progress(Phase::Working, 0, 0, 0.0);
        assert_eq!(detail(&files), "1 von 3 Objekte");
        assert_eq!(fraction(&progress(Phase::Scanning, 0, 0, 0.0)), None);
    }
}

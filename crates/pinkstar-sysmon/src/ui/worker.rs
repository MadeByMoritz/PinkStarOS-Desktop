// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Reads the system and carries out commands away from the window, which
//! stays quick while a password is asked for or a program takes its time.

use pinkstar_i18n::{mark, tr};
use pinkstar_ipc::{client::Client, Request, StateData};
use pinkstar_kit::wayland::Sender;
use pinkstar_settings::{language, Store};
use pinkstar_sysmon::{
    control::{self, ControlError},
    AppResolver, OwnerCache, Sampler, Sections, ServiceAction, Services, Signal, Snapshot,
};
use pinkstar_xdg::{launch::Command, spawn_detached, AppIndex, BaseDirs};
use std::collections::HashSet;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{
    gauges::Summary,
    lists, processes,
    readings::{self, Hardware, Reading},
    table::{Page, Query, Rows},
};

/// A process by ID and start time.
pub type Target = (u32, u64);

pub enum Work {
    Read(Query, bool),
    Act(Order),
}

/// Something to do for the user.
#[derive(Clone, Debug)]
pub enum Order {
    /// Ends programs: asks first, and insists unless they go.
    End(Vec<Target>),
    Kill(Vec<Target>),
    Pause(Vec<Target>),
    Continue(Vec<Target>),
    Nice(Vec<Target>, i32),
    Folder(Target),
    Service(String, bool, ServiceAction),
}

pub enum Reply {
    Devices(u64, Vec<Reading>, Vec<f32>, Summary),
    Rows(u64, Rows, Summary),
    Done(Result<(), Problem>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Denied,
    Gone,
    Failed,
}

impl Problem {
    pub fn text(self) -> &'static str {
        tr(match self {
            Self::Denied => mark("Dafür fehlen die Rechte."),
            Self::Gone => mark("Der Prozess läuft nicht mehr."),
            Self::Failed => mark("Aktion fehlgeschlagen."),
        })
    }
}

impl From<ControlError> for Problem {
    fn from(e: ControlError) -> Self {
        match e {
            ControlError::PermissionDenied { .. } => Self::Denied,
            ControlError::NoSuchProcess { .. } => Self::Gone,
            _ => Self::Failed,
        }
    }
}

/// Time to go by itself before a program is ended by force.
const PATIENCE: Duration = Duration::from_secs(3);

fn alive(targets: &[Target]) -> Vec<Target> {
    let here = |t: &&Target| control::still_running(t.0, t.1);
    targets.iter().filter(here).copied().collect()
}

/// Runs `program` as the administrator after asking for the password.
fn as_admin(program: &str, args: &[String]) -> Result<(), Problem> {
    let status = std::process::Command::new("pkexec")
        .arg(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|_| Problem::Denied)?;
    match status.code() {
        Some(0) => Ok(()),
        // What pkexec says when nobody or the wrong one answered.
        Some(126 | 127) => Err(Problem::Denied),
        _ => Err(Problem::Failed),
    }
}

/// Applies `change` to all that still run; what is refused is done by
/// `program` with the rights of the administrator.
fn each(
    targets: &[Target],
    change: impl Fn(u32) -> Result<(), ControlError>,
    program: &str,
    args: &[String],
) -> Result<(), Problem> {
    let here = alive(targets);
    if here.is_empty() {
        return Err(Problem::Gone);
    }
    let mut refused = Vec::new();
    for (pid, _) in here {
        match change(pid) {
            Err(ControlError::PermissionDenied { .. }) => refused.push(pid.to_string()),
            // One that went on its own in the meantime is no failure.
            Ok(()) | Err(ControlError::NoSuchProcess { .. }) => {}
            Err(e) => return Err(e.into()),
        }
    }
    if refused.is_empty() {
        return Ok(());
    }
    let args: Vec<String> = args.iter().cloned().chain(refused).collect();
    as_admin(program, &args)
}

fn signal(targets: &[Target], signal: Signal, name: &str) -> Result<(), Problem> {
    each(
        targets,
        |pid| control::send_signal(pid, signal),
        "/usr/bin/kill",
        &["-s".to_owned(), name.to_owned(), "--".to_owned()],
    )
}

fn end(targets: &[Target]) -> Result<(), Problem> {
    signal(targets, Signal::Terminate, "TERM")?;
    let until = Instant::now() + PATIENCE;
    for (pid, _) in alive(targets) {
        // A paused program hears nothing before it goes on.
        let _ = control::send_signal(pid, Signal::Continue);
    }
    while Instant::now() < until {
        if alive(targets).is_empty() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let left = alive(targets);
    if left.is_empty() {
        return Ok(());
    }
    signal(&left, Signal::Kill, "KILL")
}

fn folder((pid, start): Target, store: &Store) -> Result<(), Problem> {
    if !control::still_running(pid, start) {
        return Err(Problem::Gone);
    }
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| Problem::Denied)?;
    let mut c = Command {
        program: "pinkstar-files".into(),
        args: vec!["--select".into(), path.to_string_lossy().into_owned()],
        ..Default::default()
    };
    if let Some(v) = language::environment(store).get(language::VARIABLE) {
        c.env.push((language::VARIABLE.into(), v.into()));
    }
    spawn_detached(&c).map(drop).map_err(|_| Problem::Failed)
}

fn carry_out(order: Order, store: &Store) -> Result<(), Problem> {
    match order {
        Order::End(t) => end(&t),
        Order::Kill(t) => signal(&t, Signal::Kill, "KILL"),
        Order::Pause(t) => signal(&t, Signal::Stop, "STOP"),
        Order::Continue(t) => signal(&t, Signal::Continue, "CONT"),
        Order::Nice(t, n) => each(
            &t,
            |pid| control::set_nice(pid, n),
            "/usr/bin/renice",
            &["-n".to_owned(), n.to_string(), "-p".to_owned()],
        ),
        Order::Folder(t) => folder(t, store),
        Order::Service(name, user, action) => Services::connect()
            .act(&name, user, action)
            .then_some(())
            .ok_or(Problem::Failed),
    }
}

/// Asks the compositor which processes have windows.
#[derive(Default)]
struct Windows(Option<Client>);

impl Windows {
    fn read(&mut self) -> Option<HashSet<u32>> {
        if self.0.is_none() {
            self.0 = Client::connect(&pinkstar_ipc::socket_path()?).ok();
        }
        let answer = self.0.as_mut()?.request(&Request::State);
        let Ok(answer) = answer else {
            self.0 = None;
            return None;
        };
        let state: StateData = serde_json::from_value(answer.data?).ok()?;
        Some(
            state
                .windows
                .iter()
                .map(|w| w.pid)
                .filter(|p| *p > 0)
                .collect(),
        )
    }
}

fn summary(s: &Snapshot) -> Summary {
    Summary {
        cpu: s.cpu.total,
        memory: 100. * s.memory.used as f32 / s.memory.total.max(1) as f32,
    }
}

pub fn work(rx: mpsc::Receiver<Work>, tx: Sender<Reply>) {
    let base = BaseDirs::from_process();
    let store = Store::from_base(&base);
    let mut sampler = Sampler::new();
    let owners = OwnerCache::new();
    let mut index = AppIndex::load(&base, &language::environment(&store));
    let mut resolver = AppResolver::new(&index);
    let mut windows = Windows::default();
    let mut hardware = Hardware::default();
    let mut services = None;
    for work in rx {
        let (q, reload) = match work {
            Work::Act(order) => {
                let (tx, store) = (tx.clone(), store.clone());
                let thread = std::thread::Builder::new().name("order".into());
                let _ = thread.spawn(move || tx.send(Reply::Done(carry_out(order, &store))));
                continue;
            }
            Work::Read(q, reload) => (q, reload),
        };
        if reload {
            index = AppIndex::load(&base, &language::environment(&store));
        }
        if reload || index.reload_if_stale() {
            resolver = AppResolver::new(&index);
        }
        let reply = match q.page {
            Page::Performance => {
                let s = sampler.sample_sections(Sections {
                    process_io: false,
                    ..Sections::ALL
                });
                let cores = s.cores.iter().map(|c| c.total).collect();
                let summary = summary(s);
                Reply::Devices(
                    q.revision,
                    readings::readings(s, &mut hardware),
                    cores,
                    summary,
                )
            }
            Page::Processes | Page::Users | Page::Details => {
                let windows = windows.read();
                let source = processes::Source {
                    snapshot: sampler.sample_sections(Sections::PROCESSES),
                    owners: &owners,
                    apps: &resolver,
                    windows: windows.as_ref(),
                };
                let rows = match q.page {
                    Page::Users => processes::by_user(&source, &q),
                    Page::Details => processes::in_detail(&source, &q),
                    _ => processes::by_program(&source, &q),
                };
                Reply::Rows(q.revision, rows, summary(source.snapshot))
            }
            Page::Services => {
                let all = services.get_or_insert_with(Services::connect).list();
                let s = sampler.sample_sections(Sections {
                    cpu: true,
                    memory: true,
                    ..Sections::NONE
                });
                Reply::Rows(q.revision, lists::services(all, &q), summary(s))
            }
        };
        if !tx.send(reply) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(pid: u32) -> Target {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let rest = stat.rsplit(')').next().unwrap_or_default();
        let start = rest.split_whitespace().nth(19);
        (pid, start.and_then(|s| s.parse().ok()).unwrap_or_default())
    }

    #[test]
    fn a_process_that_took_the_number_is_left_alone() {
        let me = (std::process::id(), u64::MAX);
        assert_eq!(end(&[me]), Err(Problem::Gone));
    }

    #[test]
    fn programs_that_refuse_to_go_are_ended_by_force() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "trap : TERM; while :; do sleep 0.1; done"])
            .spawn()
            .unwrap_or_else(|e| panic!("{e}"));
        std::thread::sleep(Duration::from_millis(300));
        let t = target(child.id());
        assert!(control::still_running(t.0, t.1));
        let started = Instant::now();
        assert_eq!(end(&[t]), Ok(()));
        assert!(started.elapsed() >= PATIENCE);
        let status = child.wait().unwrap_or_else(|e| panic!("{e}"));
        assert!(!status.success());
    }
}

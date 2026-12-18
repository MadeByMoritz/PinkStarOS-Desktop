// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-touchpadd`: the service of this crate. systemd opens the socket
//! and starts it when a compositor asks; it ends when nobody listens.
//!
//! Only the angle of a circle leaves the service, and only to whoever sits
//! at the screen: where fingers are is nobody's business.

use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use evdev::{AbsoluteAxisCode as Axis, Device, EventSummary, KeyCode, PropType};
use orbit_touchpad::circle::{Circle, Pad};
use orbit_touchpad::message::{Event, Wanted};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use tracing_subscriber::EnvFilter;

/// How often new devices are looked for.
const LOOK: Duration = Duration::from_secs(4);
/// The service stays this long without anybody listening.
const LINGER: Duration = Duration::from_secs(30);

struct Touchpad {
    path: PathBuf,
    device: Device,
    circle: Circle,
    round: bool,
    at: (f64, f64),
    touched: bool,
    /// More than one finger.
    several: std::collections::BTreeSet<u16>,
    blocked: bool,
}

/// The touchpad behind `path`, if it is one.
fn open(path: &Path) -> Option<Touchpad> {
    let device = Device::open(path).ok()?;
    let has = |p: PropType| device.properties().contains(p);
    let keys = device.supported_keys()?;
    if !has(PropType::POINTER)
        || has(PropType::DIRECT)
        || !keys.contains(KeyCode::BTN_TOUCH)
        || !keys.contains(KeyCode::BTN_TOOL_FINGER)
    {
        return None;
    }
    let mut x = None;
    let mut y = None;
    for (axis, info) in device.get_absinfo().ok()? {
        match axis {
            Axis::ABS_X => x = Some(info),
            Axis::ABS_Y => y = Some(info),
            _ => {}
        }
    }
    let (x, y) = (x?, y?);
    let range = |i: &evdev::AbsInfo| (f64::from(i.minimum()), f64::from(i.maximum()));
    // Without a resolution the units are taken to be the same both ways.
    let size = |i: &evdev::AbsInfo| {
        f64::from(i.maximum() - i.minimum()) / f64::from(i.resolution().max(1))
    };
    let pad = Pad {
        x: range(&x),
        y: range(&y),
        aspect: size(&x) / size(&y).max(f64::EPSILON),
    };
    device.set_nonblocking(true).ok()?;
    let round = pad.is_round();
    tracing::info!(name = device.name(), aspect = pad.aspect, round, "touchpad");
    Some(Touchpad {
        path: path.to_owned(),
        device,
        circle: Circle::new(pad),
        round,
        at: (f64::from(x.value()), f64::from(y.value())),
        touched: false,
        several: Default::default(),
        blocked: false,
    })
}

impl Touchpad {
    /// Reads what is there; an error means the device is gone.
    fn read(&mut self, wanted: bool, out: &mut Vec<Event>) -> io::Result<()> {
        let events = match self.device.fetch_events() {
            Ok(e) => e,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e),
        };
        for event in events {
            match event.destructure() {
                EventSummary::AbsoluteAxis(_, Axis::ABS_X, v) => self.at.0 = f64::from(v),
                EventSummary::AbsoluteAxis(_, Axis::ABS_Y, v) => self.at.1 = f64::from(v),
                EventSummary::Key(_, KeyCode::BTN_TOUCH, v) => self.touched = v != 0,
                EventSummary::Key(
                    _,
                    key @ (KeyCode::BTN_TOOL_DOUBLETAP
                    | KeyCode::BTN_TOOL_TRIPLETAP
                    | KeyCode::BTN_TOOL_QUADTAP
                    | KeyCode::BTN_TOOL_QUINTTAP),
                    v,
                ) => {
                    if v != 0 {
                        self.several.insert(key.0);
                    } else {
                        self.several.remove(&key.0);
                    }
                }
                EventSummary::Synchronization(_, evdev::SynchronizationCode::SYN_REPORT, _) => {
                    self.blocked = self.touched && (self.blocked || !self.several.is_empty());
                    let one = wanted && self.touched && !self.blocked;
                    out.extend(self.circle.report(one.then_some(self.at)));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Opens touchpads that are new.
fn look(pads: &mut Vec<Touchpad>, seen: &mut Vec<PathBuf>) {
    let Ok(dir) = std::fs::read_dir("/dev/input") else {
        return;
    };
    let now: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();
    seen.retain(|p| now.contains(p));
    for path in now {
        if !seen.contains(&path) {
            pads.extend(open(&path));
            seen.push(path);
        }
    }
}

/// Whoever sits at the screen may listen: the user of the active session, or
/// the administrator.
fn allowed(stream: &UnixStream) -> bool {
    let Ok(peer) = rustix::net::sockopt::socket_peercred(stream) else {
        return false;
    };
    let uid = peer.uid.as_raw();
    let seat = std::fs::read_to_string("/run/systemd/seats/seat0").unwrap_or_default();
    uid == 0
        || seat
            .lines()
            .any(|l| l.strip_prefix("ACTIVE_UID=") == Some(uid.to_string().as_str()))
}

struct Listener {
    stream: UnixStream,
    wanted: Wanted,
}

fn welcome(stream: UnixStream) -> Option<Listener> {
    if !allowed(&stream) {
        tracing::warn!("somebody else asked");
        return None;
    }
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .ok()?;
    let mut line = String::new();
    BufReader::new(io::Read::take(&stream, 64))
        .read_line(&mut line)
        .ok()?;
    let wanted = line.parse().ok()?;
    // A compositor that hangs must not hold up the others.
    stream.set_nonblocking(true).ok()?;
    Some(Listener { stream, wanted })
}

/// The socket systemd opened for us.
fn socket() -> Result<UnixListener, String> {
    let mine = std::env::var("LISTEN_PID")
        .ok()
        .and_then(|p| p.parse().ok());
    let one = std::env::var("LISTEN_FDS").is_ok_and(|n| n == "1");
    if mine != Some(std::process::id()) || !one {
        return Err("to be started by systemd through its socket".into());
    }
    const FIRST: RawFd = 3;
    // SAFETY: systemd passes exactly this descriptor to this process, as the
    // variables above say, and nothing else here uses it.
    let fd = unsafe { OwnedFd::from_raw_fd(FIRST) };
    let listener = UnixListener::from(fd);
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(listener)
}

fn run() -> Result<(), String> {
    let door = socket()?;
    let mut pads = Vec::new();
    let mut seen = Vec::new();
    let mut listeners: Vec<Listener> = Vec::new();
    let mut looked: Option<Instant> = None;
    let mut alone = Instant::now();
    loop {
        if looked.is_none_or(|t| t.elapsed() >= LOOK) {
            looked = Some(Instant::now());
            look(&mut pads, &mut seen);
        }
        if listeners.is_empty() {
            if alone.elapsed() > LINGER {
                return Ok(());
            }
        } else {
            alone = Instant::now();
        }
        {
            let mut fds = vec![PollFd::new(&door, PollFlags::IN)];
            fds.extend(
                listeners
                    .iter()
                    .map(|l| PollFd::new(&l.stream, PollFlags::IN)),
            );
            // Nobody to tell: leave the touchpad alone.
            if !listeners.is_empty() {
                fds.extend(
                    pads.iter().map(|p: &Touchpad| {
                        PollFd::from_borrowed_fd(p.device.as_fd(), PollFlags::IN)
                    }),
                );
            }
            let wait = Timespec::try_from(LOOK).map_err(|e| e.to_string())?;
            match poll(&mut fds, Some(&wait)) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        while let Ok((stream, _)) = door.accept() {
            listeners.extend(welcome(stream));
        }
        // After the greeting only the end comes from there.
        listeners.retain(|l| {
            let mut buf = [0u8; 16];
            match io::Read::read(&mut &l.stream, &mut buf) {
                Ok(0) => false,
                Ok(_) => true,
                Err(e) => e.kind() == ErrorKind::WouldBlock,
            }
        });
        let everywhere = listeners.iter().any(|l| l.wanted == Wanted::All);
        pads.retain_mut(|pad| {
            let mut events = Vec::new();
            let wanted = !listeners.is_empty() && (pad.round || everywhere);
            let alive = pad.read(wanted, &mut events).is_ok();
            if !alive {
                // Its circle must not stay open.
                events.extend(pad.circle.report(None));
                seen.retain(|p| *p != pad.path);
            }
            for e in events {
                listeners.retain(|l| {
                    if l.wanted == Wanted::Round && !pad.round {
                        return true;
                    }
                    (&l.stream).write_all(format!("{e}\n").as_bytes()).is_ok()
                });
            }
            alive
        });
    }
}

fn main() -> ExitCode {
    orbit_cli::standard!();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("ORBIT_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .without_time()
        .init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

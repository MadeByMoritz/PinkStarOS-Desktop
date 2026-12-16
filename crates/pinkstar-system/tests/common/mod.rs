// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Test harness: a private dbus-daemon per test, mock services on their own
//! thread, and helpers to wait for events.

#![allow(dead_code)]

use std::{
    future::Future,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

use pinkstar_system::{Bus, Config, Event, EventReceiver};

/// A dbus-daemon started for one test; killed (by its own PID) on drop.
pub struct TestBus {
    child: Child,
    pub address: String,
    _dir: tempfile::TempDir,
}

impl TestBus {
    /// Starts a private bus, or returns `None` (and says so) when
    /// `dbus-daemon` is not installed, so the test can be skipped.
    pub fn start() -> Option<Self> {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let socket: PathBuf = dir.path().join("bus");
        let spawned = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .arg(format!("--address=unix:path={}", socket.display()))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("dbus-daemon not installed, skipping this bus test");
                return None;
            }
            Err(e) => panic!("dbus-daemon: {e}"),
        };
        let stdout = child.stdout.take().unwrap_or_else(|| panic!("no stdout"));
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .unwrap_or_else(|e| panic!("read address: {e}"));
        Some(Self {
            child,
            address: line.trim().to_owned(),
            _dir: dir,
        })
    }

    /// A config with every module off and both buses pointing here.
    pub fn config(&self) -> Config {
        Config {
            system_bus: Bus::Address(self.address.clone()),
            session_bus: Bus::Address(self.address.clone()),
            ..no_bus_config()
        }
    }
}

/// A config with every module off and no bus.
pub fn no_bus_config() -> Config {
    Config {
        system_bus: Bus::None,
        session_bus: Bus::None,
        power: false,
        backlight: false,
        backlight_uevents: false,
        network: false,
        network_sysfs: PathBuf::from("/nonexistent"),
        bluetooth: false,
        audio: None,
        time: false,
        notifications: None,
        tray: None,
        ..Config::default()
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Mock services running on their own thread until dropped.
pub struct Mock {
    stop: Arc<zruntime::Event>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Mock {
    /// Runs `setup` on a fresh thread; it returns a value to keep alive
    /// (connections, objects). Returns once setup has finished.
    pub fn start<F, Fut, K>(setup: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = K>,
        K: 'static,
    {
        let stop = Arc::new(zruntime::Event::new());
        let stop2 = stop.clone();
        let (tx, rx) = mpsc::channel();
        let thread = thread::spawn(move || {
            zbus::block_on(async move {
                let listener = stop2.listen();
                let keep = setup().await;
                let _ = tx.send(());
                listener.await;
                drop(keep);
            })
        });
        rx.recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|e| panic!("mock setup did not finish: {e}"));
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.notify(usize::MAX);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Connects to the test bus (inside a mock's setup).
pub async fn connect(address: &str) -> zbus::Connection {
    zbus::conn::Builder::address(address)
        .build()
        .await
        .unwrap_or_else(|e| panic!("connect: {e}"))
}

/// Waits until an event satisfies `pred`, returning what `pred` extracted.
pub fn wait_for<T>(rx: &EventReceiver, what: &str, mut pred: impl FnMut(&Event) -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if let Some(ev) = rx.recv_timeout(left) {
            if let Some(v) = pred(&ev) {
                return v;
            }
        }
    }
    panic!("timed out waiting for {what}");
}

/// Waits until `check` holds, polling the snapshot after every event.
pub fn wait_until(rx: &EventReceiver, what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            panic!("timed out waiting for {what}");
        };
        let _ = rx.recv_timeout(left.min(Duration::from_millis(200)));
    }
}

/// Waits for the result of an action.
pub fn action_result(
    rx: &EventReceiver,
    id: pinkstar_system::ActionId,
) -> pinkstar_system::Result<()> {
    wait_for(rx, "action result", |e| match e {
        Event::ActionFinished { id: i, result } if *i == id => Some(result.clone()),
        _ => None,
    })
}

/// Calls a method from the test thread through a short-lived connection
/// (used to drive mocks).
pub fn drive<B>(address: &str, dest: &str, path: &str, iface: &str, method: &str, body: &B)
where
    B: serde::Serialize + zbus::DynamicType,
{
    zbus::block_on(async {
        let conn = connect(address).await;
        conn.call_method(Some(dest), path, Some(iface), method, body)
            .await
            .unwrap_or_else(|e| panic!("{method}: {e}"));
    })
}

/// Shared log of calls the mocks received.
pub type Calls = Arc<std::sync::Mutex<Vec<String>>>;

pub fn calls() -> Calls {
    Arc::default()
}

pub fn record(calls: &Calls, s: impl Into<String>) {
    calls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(s.into());
}

pub fn has_call(calls: &Calls, s: &str) -> bool {
    calls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|c| c == s)
}

pub fn wait_call(calls: &Calls, s: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !has_call(calls, s) {
        if Instant::now() > deadline {
            panic!("mock never got {s}");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Logs to stderr when `RUST_LOG` is set, for debugging a test.
pub fn init_log() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
}

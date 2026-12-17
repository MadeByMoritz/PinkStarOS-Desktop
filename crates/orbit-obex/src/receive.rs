// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Takes files while the setting is on. Every one is asked about, and
//! silence means no.

use std::collections::HashMap;
use std::future::Future;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use orbit_i18n::tr;
use orbit_notes::{Note, Notifier};
use orbit_settings::{language, DesktopSettings, Store};
use orbit_xdg::{BaseDirs, LaunchOptions, UserDir, UserDirs};
use zbus::export::futures_core::Stream;
use zbus::{Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath};

use crate::{devices, names, number, progress, properties, text, Progress, NAME, PATH, TRANSFER};

const AGENT: &str = "/org/pinkstaros/obex/agent";
const MANAGER: &str = "org.bluez.obex.AgentManager1";
/// The service gives up on an answer after a minute.
const PATIENCE: Duration = Duration::from_secs(50);
const EVERY: Duration = Duration::from_millis(500);
/// A button also closes its notification, and that may be told first.
const BUTTON_FIRST: Duration = Duration::from_millis(400);

/// The answer to one question, given on another thread.
#[derive(Clone, Default)]
struct Answer(Arc<Mutex<Question>>);

#[derive(Default)]
struct Question {
    /// Where the file goes, or that it is not wanted.
    answer: Option<Option<PathBuf>>,
    waiting: Option<Waker>,
}

impl Answer {
    fn give(&self, path: Option<PathBuf>) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.answer = Some(path);
        if let Some(waker) = state.waiting.take() {
            waker.wake();
        }
    }
}

impl Future for Answer {
    type Output = Option<PathBuf>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match state.answer.take() {
            Some(answer) => Poll::Ready(answer),
            None => {
                state.waiting = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

enum Message {
    Offer(OwnedObjectPath, Answer),
    /// The other side gave up.
    Withdrawn,
    Pressed(u32, String),
    Closed(u32),
    /// The service is gone, and what it knew of us.
    Ended,
    Settings,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.obex.Error")]
enum Refusal {
    Rejected(String),
}

/// What the service calls.
struct Agent(Mutex<Sender<Message>>);

impl Agent {
    fn tell(&self, m: Message) -> bool {
        let tx = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        tx.send(m).is_ok()
    }
}

#[zbus::interface(name = "org.bluez.obex.Agent1")]
impl Agent {
    async fn authorize_push(&self, transfer: ObjectPath<'_>) -> Result<String, Refusal> {
        let answer = Answer::default();
        let asked = self.tell(Message::Offer(transfer.to_owned().into(), answer.clone()));
        let path = if asked { answer.await } else { None };
        path.and_then(|p| p.into_os_string().into_string().ok())
            .ok_or_else(|| Refusal::Rejected("not accepted".into()))
    }

    fn cancel(&self) {
        self.tell(Message::Withdrawn);
    }

    fn release(&self) {
        self.tell(Message::Withdrawn);
    }
}

struct Offer {
    transfer: OwnedObjectPath,
    answer: Answer,
    name: String,
    size: u64,
    device: String,
    until: Instant,
}

struct Running {
    transfer: OwnedObjectPath,
    path: PathBuf,
    size: u64,
    device: String,
}

struct Receive {
    conn: Connection,
    notes: Notifier,
    store: Store,
    base: BaseDirs,
    registered: bool,
    /// Questions by their notification.
    offers: HashMap<u32, Offer>,
    running: Vec<Running>,
    /// Files that arrived, by the notification about them.
    arrived: HashMap<u32, PathBuf>,
    /// Notifications that are gone, and when that counts.
    closed: Vec<(u32, Instant)>,
}

impl Receive {
    /// Registers or leaves, as the setting says.
    fn follow(&mut self) {
        let wanted = self
            .store
            .load::<DesktopSettings>()
            .value
            .bluetooth
            .receive_files;
        if wanted == self.registered {
            return;
        }
        let body = (ObjectPath::from_static_str_unchecked(AGENT),);
        let method = if wanted {
            "RegisterAgent"
        } else {
            "UnregisterAgent"
        };
        let call = self
            .conn
            .call_method(Some(NAME), PATH, Some(MANAGER), method, &body);
        match zbus::block_on(call) {
            Ok(_) => self.registered = wanted,
            Err(e) => {
                tracing::warn!(error = %e, "no files over Bluetooth");
                self.registered = false;
            }
        }
        if !wanted {
            self.refuse_all();
        }
    }

    fn refuse_all(&mut self) {
        for (id, offer) in self.offers.drain() {
            offer.answer.give(None);
            self.notes.close(id);
        }
    }

    fn ask(&mut self, transfer: OwnedObjectPath, answer: Answer) {
        language::apply(&self.store);
        let props = properties(&self.conn, transfer.as_str(), TRANSFER).unwrap_or_default();
        let name = names::safe(&text(&props, "Name").unwrap_or_default());
        let size = number(&props, "Size").unwrap_or(0);
        let device = text(&props, "Session")
            .and_then(|s| properties(&self.conn, &s, "org.bluez.obex.Session1").ok())
            .and_then(|s| text(&s, "Destination"))
            .map_or_else(
                || tr("Ein unbekanntes Gerät").to_owned(),
                |address| devices::name_of(&address),
            );
        let body = if size > 0 {
            format!("{name}, {}", readable(size))
        } else {
            name.clone()
        };
        let id = self.notes.ask(&Note {
            icon: "bluetooth",
            title: &tr!("„{gerät}“ möchte eine Datei senden", gerät = device),
            body: &body,
            actions: &[("accept", tr("Annehmen")), ("refuse", tr("Ablehnen"))],
        });
        if id == 0 {
            // Nobody can be asked.
            answer.give(None);
            return;
        }
        self.offers.insert(
            id,
            Offer {
                transfer,
                answer,
                name,
                size,
                device,
                until: Instant::now() + PATIENCE,
            },
        );
    }

    fn folder(&self) -> PathBuf {
        let dirs = UserDirs::load(&self.base);
        let folder = dirs
            .get(UserDir::Download)
            .map_or_else(|| self.base.home.clone(), |p| p.to_path_buf());
        if let Err(e) = std::fs::create_dir_all(&folder) {
            tracing::warn!(error = %e, "no folder for downloads");
            return self.base.home.clone();
        }
        folder
    }

    fn pressed(&mut self, id: u32, key: &str) {
        if let Some(path) = self.arrived.get(&id) {
            let env = language::environment(&self.store);
            let target = match key {
                "folder" => path.parent().unwrap_or(path),
                _ => path,
            };
            let options = LaunchOptions::default();
            if let Err(e) = orbit_xdg::launch::open_path(target, &options, &env) {
                tracing::warn!(error = %e, "not opened");
            }
            return;
        }
        // A click beside the buttons is no answer.
        if key != "accept" && key != "refuse" {
            return;
        }
        let Some(offer) = self.offers.remove(&id) else {
            return;
        };
        if key == "refuse" {
            offer.answer.give(None);
            return;
        }
        let path = names::free(&self.folder(), &offer.name);
        offer.answer.give(Some(path.clone()));
        self.running.push(Running {
            transfer: offer.transfer,
            path,
            size: offer.size,
            device: offer.device,
        });
    }

    /// Looks after questions nobody answers and files on their way.
    fn tick(&mut self) {
        let now = Instant::now();
        let (due, waiting) = std::mem::take(&mut self.closed)
            .into_iter()
            .partition(|(_, at)| *at <= now);
        self.closed = waiting;
        for (id, _) in due {
            if let Some(offer) = self.offers.remove(&id) {
                offer.answer.give(None);
            }
            self.arrived.remove(&id);
        }
        let late: Vec<u32> = self
            .offers
            .iter()
            .filter(|(_, o)| o.until <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            if let Some(offer) = self.offers.remove(&id) {
                offer.answer.give(None);
            }
            self.notes.close(id);
        }
        let running = std::mem::take(&mut self.running);
        for r in running {
            let arrived = match progress(&self.conn, r.transfer.as_str()) {
                Progress::Waiting | Progress::Running(_) => {
                    self.running.push(r);
                    continue;
                }
                Progress::Done => true,
                Progress::Failed => false,
                // It may be forgotten before anybody looked.
                Progress::Gone => std::fs::metadata(&r.path)
                    .is_ok_and(|m| m.len() > 0 && (r.size == 0 || m.len() == r.size)),
            };
            self.ended(r, arrived);
        }
    }

    fn ended(&mut self, r: Running, arrived: bool) {
        language::apply(&self.store);
        let name = r.path.file_name().unwrap_or_default().to_string_lossy();
        if !arrived {
            self.notes.show(&Note {
                icon: "dialog-warning",
                title: &tr!("„{name}“ kam nicht an", name = name),
                body: &tr!(
                    "Die Verbindung zu „{gerät}“ ist abgerissen.",
                    gerät = r.device
                ),
                actions: &[],
            });
            return;
        }
        let folder = r.path.parent().unwrap_or(&r.path).display().to_string();
        let id = self.notes.show(&Note {
            icon: "bluetooth",
            title: &tr!("„{name}“ ist angekommen", name = name),
            body: &tr!(
                "Von „{gerät}“, liegt unter {pfad}",
                gerät = r.device,
                pfad = folder
            ),
            actions: &[
                ("default", tr("Öffnen")),
                ("open", tr("Öffnen")),
                ("folder", tr("Ordner anzeigen")),
            ],
        });
        self.arrived.insert(id, r.path);
    }

    fn handle(&mut self, m: Message) {
        match m {
            Message::Offer(transfer, answer) => self.ask(transfer, answer),
            Message::Withdrawn => self.refuse_all(),
            Message::Pressed(id, key) => self.pressed(id, &key),
            Message::Closed(id) => {
                if self.offers.contains_key(&id) || self.arrived.contains_key(&id) {
                    self.closed.push((id, Instant::now() + BUTTON_FIRST));
                }
            }
            Message::Ended => {
                self.registered = false;
                self.refuse_all();
                self.follow();
            }
            Message::Settings => self.follow(),
        }
    }
}

/// Sizes as the makers of drives count.
fn readable(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} kB", bytes / 1_000),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// Tells when the service comes back after a crash.
fn watch_service(conn: &Connection, tx: Sender<Message>) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, NAME)
        .build()?;
    let mut stream = zbus::block_on(MessageStream::for_match_rule(rule, conn, None))?;
    std::thread::Builder::new()
        .name("obex-service".into())
        .spawn(move || loop {
            let next = zbus::block_on(std::future::poll_fn(|cx| {
                Pin::new(&mut stream).poll_next(cx)
            }));
            let Some(Ok(m)) = next else {
                return;
            };
            // Its end counts: registering again starts it again, and that
            // start needs no answer.
            let ended = m
                .body()
                .deserialize::<(String, String, String)>()
                .is_ok_and(|(_, _, new)| new.is_empty());
            if ended && tx.send(Message::Ended).is_err() {
                return;
            }
        })
        .map(|_| ())
        .map_err(zbus::Error::from)
}

fn watch_settings(store: &Store, tx: Sender<Message>) -> std::io::Result<()> {
    let mut watcher = store.watch()?;
    std::thread::Builder::new()
        .name("obex-settings".into())
        .spawn(move || loop {
            let fd = watcher.as_fd();
            let mut fds = [rustix::event::PollFd::new(
                &fd,
                rustix::event::PollFlags::IN,
            )];
            match rustix::event::poll(&mut fds, None) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "settings are not watched");
                    return;
                }
            }
            if !watcher.dispatch().is_empty() && tx.send(Message::Settings).is_err() {
                return;
            }
        })
        .map(|_| ())
}

/// Runs until the session bus is gone.
pub fn run(store: Store, base: BaseDirs) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, rx) = mpsc::channel();
    let notes = Notifier::connect()?;
    let pressed = tx.clone();
    notes.on_action(move |id, key| pressed.send(Message::Pressed(id, key)).is_ok())?;
    let closed = tx.clone();
    notes.on_closed(move |id| closed.send(Message::Closed(id)).is_ok())?;
    let agent = Agent(Mutex::new(tx.clone()));
    let conn = zbus::block_on(async {
        zbus::connection::Builder::session()
            .serve_at(AGENT, agent)
            .build()
            .await
    })?;
    watch_service(&conn, tx.clone())?;
    watch_settings(&store, tx)?;
    let mut me = Receive {
        conn,
        notes,
        store,
        base,
        registered: false,
        offers: HashMap::new(),
        running: Vec::new(),
        arrived: HashMap::new(),
        closed: Vec::new(),
    };
    me.follow();
    serve(&mut me, &rx);
    Ok(())
}

fn serve(me: &mut Receive, rx: &Receiver<Message>) {
    loop {
        let busy = !(me.offers.is_empty() && me.running.is_empty() && me.closed.is_empty());
        let next = if busy {
            rx.recv_timeout(EVERY)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match next {
            Ok(m) => me.handle(m),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        me.tick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_readable() {
        assert_eq!(readable(12), "12 B");
        assert_eq!(readable(4_200), "4 kB");
        assert_eq!(readable(3_250_000), "3.2 MB");
    }

    #[test]
    fn an_answer_reaches_the_one_who_waits() {
        let answer = Answer::default();
        let other = answer.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            other.give(Some("/a".into()));
        });
        assert_eq!(zbus::block_on(answer), Some(PathBuf::from("/a")));
        assert!(t.join().is_ok());
    }
}

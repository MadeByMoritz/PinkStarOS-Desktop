// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Watches the clipboard through `ext_data_control_v1`: reads what is
//! copied, and offers it again when the program it came from has ended or
//! when an older entry is chosen.

use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::event::{eventfd, poll, EventfdFlags, PollFd, PollFlags, Timespec};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1},
};

use crate::store::{is_secret, wanted, Entry, Store, LARGEST, OWN};

/// A program that says nothing for so long has nothing to say.
const PATIENCE: Duration = Duration::from_secs(3);

pub type Shared = Arc<Mutex<Store>>;

pub fn lock(store: &Shared) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

type Parts = Vec<(String, Arc<[u8]>)>;

enum Order {
    /// Put this entry on the clipboard.
    Offer(u64),
    /// A copy was read.
    Read(u64, Parts),
}

/// Orders for the thread that watches.
#[derive(Clone)]
pub struct Keeper {
    orders: Sender<Order>,
    bell: Arc<OwnedFd>,
}

impl Keeper {
    /// Starts watching. `history` says whether more than the last copy is
    /// to be remembered.
    pub fn start(
        store: Shared,
        history: impl Fn() -> bool + Send + 'static,
    ) -> Result<Self, String> {
        let bell = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)
            .map_err(|e| e.to_string())?;
        let (orders, list) = mpsc::channel();
        let me = Self {
            orders,
            bell: Arc::new(bell),
        };
        let mine = me.clone();
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || {
                if let Err(e) = watch(&conn, mine, &list, store, history) {
                    tracing::error!("the clipboard is not watched any more: {e}");
                    // Nothing is left to do without the compositor.
                    std::process::exit(0);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(me)
    }

    pub fn offer(&self, id: u64) {
        self.send(Order::Offer(id));
    }

    fn send(&self, order: Order) {
        if self.orders.send(order).is_ok() {
            let _ = rustix::io::write(&self.bell, &1u64.to_ne_bytes());
        }
    }
}

struct Watch {
    keeper: Keeper,
    store: Shared,
    manager: ExtDataControlManagerV1,
    device: ExtDataControlDeviceV1,
    /// The offer being described, and the forms it has.
    arriving: Option<(ExtDataControlOfferV1, Vec<String>)>,
    /// Counts selections, so that a slow read is not taken for a new one.
    number: u64,
    /// The entry on the clipboard, if it is one of ours.
    current: Option<u64>,
    source: Option<ExtDataControlSourceV1>,
}

fn watch(
    conn: &Connection,
    keeper: Keeper,
    orders: &Receiver<Order>,
    store: Shared,
    history: impl Fn() -> bool,
) -> Result<(), String> {
    let bell = Arc::clone(&keeper.bell);
    let (globals, mut queue) = registry_queue_init::<Watch>(conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let manager: ExtDataControlManagerV1 =
        globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let device = manager.get_data_device(&seat, &qh, ());
    let mut me = Watch {
        keeper,
        store,
        manager,
        device,
        arriving: None,
        number: 0,
        current: None,
        source: None,
    };
    loop {
        queue.dispatch_pending(&mut me).map_err(|e| e.to_string())?;
        while let Ok(order) = orders.try_recv() {
            match order {
                Order::Offer(id) => me.offer(id, &qh),
                Order::Read(number, parts) => {
                    let id = lock(&me.store).add(parts, history());
                    if number == me.number {
                        me.current = id;
                    }
                }
            }
        }
        harmless(conn.flush())?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let fd = guard.connection_fd();
        let mut fds = [
            PollFd::new(&fd, PollFlags::IN),
            PollFd::new(&*bell, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.to_string()),
        }
        let (wayland, rang) = (fds[0].revents(), !fds[1].revents().is_empty());
        if rang {
            let _ = rustix::io::read(&*bell, &mut [0u8; 8]);
        }
        if wayland.is_empty() {
            drop(guard);
        } else {
            harmless(guard.read())?;
        }
    }
}

/// "Nothing there right now" is no reason to stop.
fn harmless<T>(result: Result<T, WaylandError>) -> Result<(), String> {
    match result {
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
        other => other.map(|_| ()).map_err(|e| e.to_string()),
    }
}

impl Watch {
    fn offer(&mut self, id: u64, qh: &QueueHandle<Self>) {
        let Some(entry) = lock(&self.store).get(id).cloned() else {
            return;
        };
        let source = self.manager.create_data_source(qh, entry.clone());
        for mime in entry.offers() {
            source.offer(mime);
        }
        self.device.set_selection(Some(&source));
        self.current = Some(id);
        self.source = Some(source);
    }

    fn selected(&mut self, chosen: Option<ExtDataControlOfferV1>, qh: &QueueHandle<Self>) {
        self.number += 1;
        let forms = match (self.arriving.take(), &chosen) {
            (Some((offer, forms)), Some(c)) if offer == *c => forms,
            (Some((offer, _)), _) => {
                offer.destroy();
                Vec::new()
            }
            (None, _) => Vec::new(),
        };
        let Some(offer) = chosen else {
            // The program is gone. What it had copied is not.
            if let Some(id) = self.current.take() {
                self.offer(id, qh);
            }
            return;
        };
        if forms.iter().any(|f| f == OWN) {
            offer.destroy();
            return;
        }
        self.current = None;
        if is_secret(&forms) {
            offer.destroy();
            return;
        }
        let mut pipes = Vec::new();
        for form in wanted(&forms) {
            match rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC) {
                Ok((from, to)) => {
                    offer.receive(form.clone(), to.as_fd());
                    pipes.push((form, from));
                }
                Err(e) => tracing::warn!("not read: {e}"),
            }
        }
        offer.destroy();
        let (keeper, number) = (self.keeper.clone(), self.number);
        let spawned = std::thread::Builder::new()
            .name("clipboard-read".into())
            .spawn(move || {
                let parts = pipes
                    .into_iter()
                    .filter_map(|(form, from)| Some((form, read(from)?.into())))
                    .collect();
                keeper.send(Order::Read(number, parts));
            });
        if let Err(e) = spawned {
            tracing::warn!("not read: {e}");
        }
    }
}

/// Reads to the end; `None` for too much or too slow.
fn read(from: OwnedFd) -> Option<Vec<u8>> {
    let mut file = std::fs::File::from(from);
    let mut out = Vec::new();
    let mut part = vec![0u8; 64 * 1024];
    let mut end = Instant::now() + PATIENCE;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let time = Timespec::try_from(left).ok()?;
        let mut fds = [PollFd::new(&file, PollFlags::IN | PollFlags::HUP)];
        match poll(&mut fds, Some(&time)) {
            Ok(0) => return None,
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => return None,
        }
        match file.read(&mut part) {
            Ok(0) => return Some(out),
            Ok(n) => {
                out.extend_from_slice(&part[..n]);
                end = Instant::now() + PATIENCE;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
        if out.len() > LARGEST {
            return None;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Watch {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Watch: ignore WlSeat);
delegate_noop!(Watch: ignore ExtDataControlManagerV1);

impl Dispatch<ExtDataControlDeviceV1, ()> for Watch {
    fn event(
        me: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: device::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { id } => {
                if let Some((old, _)) = me.arriving.replace((id, Vec::new())) {
                    old.destroy();
                }
            }
            device::Event::Selection { id } => me.selected(id, qh),
            device::Event::PrimarySelection { .. } => {
                // Marking text is not copying it.
                if let Some((offer, _)) = me.arriving.take() {
                    offer.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(Watch, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for Watch {
    fn event(
        me: &mut Self,
        of: &ExtDataControlOfferV1,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (offer::Event::Offer { mime_type }, Some((arriving, forms))) =
            (event, me.arriving.as_mut())
        {
            if arriving == of {
                forms.push(mime_type);
            }
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Entry> for Watch {
    fn event(
        me: &mut Self,
        of: &ExtDataControlSourceV1,
        event: source::Event,
        entry: &Entry,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { mime_type, fd } => {
                let content = entry.content(&mime_type).unwrap_or_default();
                // The other side may take its time, or never read.
                let spawned = std::thread::Builder::new()
                    .name("clipboard-send".into())
                    .spawn(move || {
                        let _ = std::fs::File::from(fd).write_all(&content);
                    });
                if let Err(e) = spawned {
                    tracing::warn!("not handed over: {e}");
                }
            }
            source::Event::Cancelled => {
                of.destroy();
                if me.source.as_ref() == Some(of) {
                    me.source = None;
                }
            }
            _ => {}
        }
    }
}

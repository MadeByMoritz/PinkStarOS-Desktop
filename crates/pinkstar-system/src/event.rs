// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Delivery of events from the background thread to the client.
//!
//! The queue is a plain mutex-protected deque plus an eventfd. The eventfd
//! becomes readable whenever the queue is non-empty, so a calloop client
//! registers it as a `Generic` source and drains the queue in the callback.
//! Snapshot events replace an older queued snapshot of the same module: a
//! client that is busy for a while gets the latest state once instead of every
//! intermediate step, and the queue stays bounded by the number of modules
//! plus the discrete events.

use std::{
    collections::VecDeque,
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use rustix::event::{EventfdFlags, PollFd, PollFlags};

use crate::Event;

/// Locks a mutex, recovering the data if another thread panicked while
/// holding it. The protected values stay consistent because every critical
/// section in this crate only replaces whole values.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Shared {
    queue: Mutex<VecDeque<Event>>,
    wake: OwnedFd,
}

impl Shared {
    fn signal(&self) {
        // A full counter (EAGAIN) still leaves the fd readable, which is all
        // that matters, so the result is ignored on purpose.
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }

    fn clear(&self) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.wake, &mut buf);
    }
}

/// Sending half, owned by the background tasks.
#[derive(Clone)]
pub(crate) struct EventSender {
    shared: Arc<Shared>,
}

impl EventSender {
    pub(crate) fn send(&self, event: Event) {
        let mut queue = lock(&self.shared.queue);
        if let Some(key) = event.coalesce_key() {
            if let Some(slot) = queue.iter_mut().find(|e| e.coalesce_key() == Some(key)) {
                *slot = event;
                return;
            }
        }
        queue.push_back(event);
        drop(queue);
        self.shared.signal();
    }
}

/// Receiving half, owned by the client.
///
/// Integrate it into an event loop by watching [`AsFd::as_fd`] for
/// readability and calling [`EventReceiver::drain`] when it fires.
pub struct EventReceiver {
    shared: Arc<Shared>,
}

impl EventReceiver {
    /// Takes the next queued event without blocking.
    pub fn try_recv(&self) -> Option<Event> {
        let mut queue = lock(&self.shared.queue);
        let event = queue.pop_front();
        if queue.is_empty() {
            // Clearing under the lock pairs with `send`, which signals after
            // pushing: an event pushed after this point signals again.
            self.shared.clear();
        }
        event
    }

    /// Takes all queued events without blocking.
    pub fn drain(&self) -> Vec<Event> {
        let mut queue = lock(&self.shared.queue);
        self.shared.clear();
        queue.drain(..).collect()
    }

    /// Waits up to `timeout` for the next event.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Event> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = self.try_recv() {
                return Some(event);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            let ts = rustix::event::Timespec::try_from(left).ok()?;
            let mut fds = [PollFd::new(&self.shared.wake, PollFlags::IN)];
            match rustix::event::poll(&mut fds, Some(&ts)) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return None,
            }
        }
    }
}

impl AsFd for EventReceiver {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.shared.wake.as_fd()
    }
}

pub(crate) fn channel() -> io::Result<(EventSender, EventReceiver)> {
    let wake = rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
    let shared = Arc::new(Shared {
        queue: Mutex::new(VecDeque::new()),
        wake,
    });
    Ok((
        EventSender {
            shared: shared.clone(),
        },
        EventReceiver { shared },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backlight::BacklightState, ActionId, Event};

    fn readable(rx: &EventReceiver) -> bool {
        let mut fds = [PollFd::new(rx, PollFlags::IN)];
        let zero = rustix::event::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        rustix::event::poll(&mut fds, Some(&zero)).unwrap_or(0) > 0
    }

    #[test]
    fn fd_tracks_queue() -> io::Result<()> {
        let (tx, rx) = channel()?;
        assert!(!readable(&rx));
        tx.send(Event::ActionFinished {
            id: ActionId(1),
            result: Ok(()),
        });
        assert!(readable(&rx));
        assert!(rx.try_recv().is_some());
        assert!(!readable(&rx));
        assert!(rx.recv_timeout(Duration::from_millis(5)).is_none());
        Ok(())
    }

    #[test]
    fn snapshots_coalesce() -> io::Result<()> {
        let (tx, rx) = channel()?;
        let mut a = BacklightState::default();
        tx.send(Event::Backlight(a.clone()));
        tx.send(Event::ActionFinished {
            id: ActionId(7),
            result: Ok(()),
        });
        a.devices.push(crate::backlight::BacklightDevice {
            name: "x".into(),
            kind: crate::backlight::BacklightKind::Raw,
            brightness: 1,
            max_brightness: 2,
        });
        tx.send(Event::Backlight(a.clone()));
        let events = rx.drain();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], Event::Backlight(a));
        assert!(!readable(&rx));
        Ok(())
    }
}

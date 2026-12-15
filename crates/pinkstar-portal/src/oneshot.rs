// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A single-value channel between a frontend thread and the async D-Bus
//! handler waiting for the answer. Dropping the sender without answering
//! or cancelling the request wakes the receiver with `None`.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

struct Slot<T> {
    value: Mutex<Option<T>>,
    closed: AtomicBool,
    event: zruntime::Event,
}

/// The answering half. Consumed by [`Reply::send`].
pub struct Reply<T> {
    slot: Arc<Slot<T>>,
}

/// The waiting half.
pub(crate) struct Answer<T> {
    slot: Arc<Slot<T>>,
}

pub(crate) fn channel<T>() -> (Reply<T>, Answer<T>) {
    let slot = Arc::new(Slot {
        value: Mutex::new(None),
        closed: AtomicBool::new(false),
        event: zruntime::Event::new(),
    });
    (Reply { slot: slot.clone() }, Answer { slot })
}

impl<T> Reply<T> {
    /// Delivers the answer. Returns it back if the request was already
    /// cancelled or answered.
    pub fn send(self, value: T) -> Result<(), T> {
        if self.slot.closed.load(Ordering::Acquire) {
            return Err(value);
        }
        let mut v = self
            .slot
            .value
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if v.is_some() {
            return Err(value);
        }
        *v = Some(value);
        drop(v);
        self.slot.event.notify(usize::MAX);
        Ok(())
    }

    /// Whether the request was cancelled (by the application or because
    /// the portal shuts down); a frontend can stop showing its dialog.
    pub fn is_cancelled(&self) -> bool {
        self.slot.closed.load(Ordering::Acquire)
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        self.slot.closed.store(true, Ordering::Release);
        self.slot.event.notify(usize::MAX);
    }
}

impl<T> Answer<T> {
    pub(crate) fn canceller(&self) -> Canceller
    where
        T: Send + 'static,
    {
        let slot = self.slot.clone();
        Canceller(Box::new(move || {
            slot.closed.store(true, Ordering::Release);
            slot.event.notify(usize::MAX);
        }))
    }

    /// Waits for the answer; `None` when cancelled or dropped unanswered.
    pub(crate) async fn recv(self) -> Option<T> {
        loop {
            let listener = self.slot.event.listen();
            if let Some(v) = self
                .slot
                .value
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                return Some(v);
            }
            if self.slot.closed.load(Ordering::Acquire) {
                return None;
            }
            listener.await;
        }
    }
}

/// Cancels a pending answer from elsewhere (the `Close` method).
pub(crate) struct Canceller(Box<dyn Fn() + Send + Sync>);

impl Canceller {
    pub(crate) fn cancel(&self) {
        (self.0)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_value() {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(5);
        });
        assert_eq!(zbus::block_on(rx.recv()), Some(5));
    }

    #[test]
    fn dropped_sender_gives_none() {
        let (tx, rx) = channel::<u8>();
        drop(tx);
        assert_eq!(zbus::block_on(rx.recv()), None);
    }

    #[test]
    fn cancel_wins_over_late_answer() {
        let (tx, rx) = channel::<u8>();
        rx.canceller().cancel();
        assert!(tx.is_cancelled());
        assert_eq!(zbus::block_on(rx.recv()), None);
        let (tx, rx) = channel();
        let c = rx.canceller();
        c.cancel();
        assert_eq!(tx.send(1), Err(1));
        assert_eq!(zbus::block_on(rx.recv()), None);
    }
}

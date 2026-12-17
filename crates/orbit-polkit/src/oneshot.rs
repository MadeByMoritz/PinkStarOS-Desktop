// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The result of a session thread for the async D-Bus handler.

use std::sync::{Arc, Mutex};

struct Slot<T> {
    value: Mutex<Option<T>>,
    event: zruntime::Event,
}

/// Sends once from any thread.
pub(crate) struct Sender<T> {
    slot: Arc<Slot<T>>,
}

/// Awaited once.
pub(crate) struct Receiver<T> {
    slot: Arc<Slot<T>>,
}

pub(crate) fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let slot = Arc::new(Slot {
        value: Mutex::new(None),
        event: zruntime::Event::new(),
    });
    (Sender { slot: slot.clone() }, Receiver { slot })
}

impl<T> Sender<T> {
    pub(crate) fn send(self, v: T) {
        *self
            .slot
            .value
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(v);
        self.slot.event.notify(usize::MAX);
    }
}

impl<T> Receiver<T> {
    pub(crate) async fn recv(self) -> T {
        loop {
            let listener = self.slot.event.listen();
            if let Some(v) = self
                .slot
                .value
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                return v;
            }
            listener.await;
        }
    }
}

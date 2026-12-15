// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shared context of the background runtime: task spawning, actions and the
//! snapshot cells that turn state changes into events.

use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use zbus::Connection;
use zruntime::{SharedRuntime, Task};

use crate::{
    event::{lock, EventSender},
    ActionId, Event, Result,
};

struct Inner {
    rt: SharedRuntime,
    events: EventSender,
    tasks: Mutex<Vec<Task<(), zruntime::Shared>>>,
    next_action: AtomicU64,
    stopped: AtomicBool,
    system: Mutex<Option<Connection>>,
    session: Mutex<Option<Connection>>,
}

/// Cheap to clone; every module handle keeps one.
#[derive(Clone)]
pub(crate) struct Ctx {
    inner: Arc<Inner>,
}

impl Ctx {
    pub(crate) fn new(
        rt: SharedRuntime,
        events: EventSender,
        system: Option<Connection>,
        session: Option<Connection>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                rt,
                events,
                tasks: Mutex::new(Vec::new()),
                next_action: AtomicU64::new(1),
                stopped: AtomicBool::new(false),
                system: Mutex::new(system),
                session: Mutex::new(session),
            }),
        }
    }

    pub(crate) fn rt(&self) -> &SharedRuntime {
        &self.inner.rt
    }

    pub(crate) fn events(&self) -> &EventSender {
        &self.inner.events
    }

    pub(crate) fn system(&self) -> Option<Connection> {
        lock(&self.inner.system).clone()
    }

    pub(crate) fn session(&self) -> Option<Connection> {
        lock(&self.inner.session).clone()
    }

    /// Spawns a long-running task that is cancelled on shutdown.
    pub(crate) fn spawn(&self, name: &'static str, fut: impl Future<Output = ()> + Send + 'static) {
        if self.inner.stopped.load(Ordering::Acquire) {
            return;
        }
        let task = self.inner.rt.spawn(name, fut);
        let mut tasks = lock(&self.inner.tasks);
        tasks.retain(|t| !t.is_finished());
        tasks.push(task);
    }

    /// Runs `fut` in the background and reports its outcome as
    /// [`Event::ActionFinished`].
    pub(crate) fn action(
        &self,
        name: &'static str,
        fut: impl Future<Output = Result<()>> + Send + 'static,
    ) -> ActionId {
        let id = self.next_id();
        self.run_action(id, name, fut);
        id
    }

    /// Reserves an action id, for actions whose future needs to know it.
    pub(crate) fn next_id(&self) -> ActionId {
        ActionId(self.inner.next_action.fetch_add(1, Ordering::Relaxed))
    }

    /// Like [`Ctx::action`] with an id from [`Ctx::next_id`].
    pub(crate) fn run_action(
        &self,
        id: ActionId,
        name: &'static str,
        fut: impl Future<Output = Result<()>> + Send + 'static,
    ) {
        let events = self.inner.events.clone();
        self.spawn(name, async move {
            let result = fut.await;
            if let Err(e) = &result {
                tracing::debug!(action = name, error = %e, "action failed");
            }
            events.send(Event::ActionFinished { id, result });
        });
    }

    /// Cancels every task and drops the bus connections so the runtime has
    /// nothing left to run.
    pub(crate) fn shutdown(&self) {
        self.inner.stopped.store(true, Ordering::Release);
        let tasks = std::mem::take(&mut *lock(&self.inner.tasks));
        drop(tasks);
        lock(&self.inner.system).take();
        lock(&self.inner.session).take();
    }
}

/// A module snapshot plus the rule to wrap it into an event.
///
/// Every change goes through [`StateCell::update`], which emits an event only
/// if the snapshot really changed. That keeps chatty services (signal
/// strength, volume ramps) from waking the client for nothing.
pub(crate) struct StateCell<T> {
    state: Mutex<T>,
    events: EventSender,
    wrap: fn(T) -> Event,
}

impl<T: Clone + PartialEq> StateCell<T> {
    pub(crate) fn new(initial: T, events: EventSender, wrap: fn(T) -> Event) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(initial),
            events,
            wrap,
        })
    }

    pub(crate) fn get(&self) -> T {
        lock(&self.state).clone()
    }

    /// Applies `f` and emits the new snapshot if it differs from the old one.
    pub(crate) fn update(&self, f: impl FnOnce(&mut T)) {
        let mut state = lock(&self.state);
        let before = state.clone();
        f(&mut state);
        if *state != before {
            // Sent under the state lock so snapshots can never overtake
            // each other on their way into the queue.
            self.events.send((self.wrap)(state.clone()));
        }
    }

    /// Reads part of the state without cloning all of it.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&lock(&self.state))
    }

    /// Sends an event that is not a snapshot, such as a request or a signal.
    pub(crate) fn send(&self, event: Event) {
        self.events.send(event);
    }
}

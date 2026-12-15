// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Results from worker threads to the UI thread: a queue plus an eventfd
//! that is readable while results wait, the same pattern as the
//! `EventReceiver` of `pinkstar-system`. A calloop client registers the fd
//! as a `Generic` source and drains the queue in its callback.

use std::{
    collections::VecDeque,
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use rustix::event::{EventfdFlags, PollFd, PollFlags};

/// Locks a mutex, recovering the data if another thread panicked while
/// holding it; every critical section here replaces whole values.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Shared<T> {
    queue: Mutex<VecDeque<T>>,
    wake: OwnedFd,
}

/// Sending half, held by the workers.
pub(crate) struct Sender<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}

impl<T> Sender<T> {
    pub(crate) fn send(&self, item: T) {
        lock(&self.shared.queue).push_back(item);
        // A full counter still leaves the fd readable, which is all that
        // matters.
        let _ = rustix::io::write(&self.shared.wake, &1u64.to_ne_bytes());
    }
}

/// Receiving half for the UI thread. Watch [`AsFd::as_fd`] for
/// readability and call [`Events::drain`].
pub struct Events<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Events<T> {
    fn clear(&self) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.shared.wake, &mut buf);
    }

    /// Takes the next result without blocking.
    pub fn try_recv(&self) -> Option<T> {
        let mut q = lock(&self.shared.queue);
        let item = q.pop_front();
        if q.is_empty() {
            self.clear();
        }
        item
    }

    /// Takes all waiting results.
    pub fn drain(&self) -> Vec<T> {
        let mut q = lock(&self.shared.queue);
        self.clear();
        q.drain(..).collect()
    }

    /// Waits up to `timeout` for a result.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<T> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(item) = self.try_recv() {
                return Some(item);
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

impl<T> AsFd for Events<T> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.shared.wake.as_fd()
    }
}

pub(crate) fn channel<T>() -> io::Result<(Sender<T>, Events<T>)> {
    let wake = rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
    let shared = Arc::new(Shared {
        queue: Mutex::new(VecDeque::new()),
        wake,
    });
    Ok((
        Sender {
            shared: shared.clone(),
        },
        Events { shared },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readable<T>(e: &Events<T>) -> bool {
        let mut fds = [PollFd::new(e, PollFlags::IN)];
        let zero = rustix::event::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        rustix::event::poll(&mut fds, Some(&zero)).unwrap_or(0) > 0
    }

    #[test]
    fn fd_follows_queue() -> io::Result<()> {
        let (tx, rx) = channel::<u32>()?;
        assert!(!readable(&rx));
        tx.send(1);
        tx.send(2);
        assert!(readable(&rx));
        assert_eq!(rx.try_recv(), Some(1));
        assert!(readable(&rx));
        assert_eq!(rx.drain(), [2]);
        assert!(!readable(&rx));
        assert_eq!(rx.recv_timeout(Duration::from_millis(5)), None);
        let tx2 = tx.clone();
        std::thread::spawn(move || tx2.send(7));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Some(7));
        Ok(())
    }
}

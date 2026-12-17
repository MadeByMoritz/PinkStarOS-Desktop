// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Background decoding with a cache: the image to show first, its
//! neighbours afterwards.
//!
//! [`Loader::show`] puts the current image at the front and replaces all
//! queued work; [`Loader::preload`] queues neighbours behind it. Requests
//! that are no longer wanted are dropped before they start; a decode that
//! already runs finishes and lands in the cache, where it is likely useful
//! soon. The cache keeps decoded images up to a byte budget and forgets the
//! least recently used first. Results arrive through [`Events`].

use std::{
    collections::{HashMap, VecDeque},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::SystemTime,
};

use crate::{
    decode::{decode_file, DecodeOptions, Decoded},
    error::ImageError,
    queue::{self, lock, Events, Sender},
};

/// A finished request.
#[derive(Debug)]
pub struct Loaded {
    /// The file.
    pub path: PathBuf,
    /// The options it was decoded with.
    pub options: DecodeOptions,
    /// The image or why it failed.
    pub result: Result<Arc<Decoded>, Arc<ImageError>>,
    /// Whether it was requested with [`Loader::show`] (as opposed to a
    /// preload).
    pub shown: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    options: DecodeOptions,
}

struct CacheEntry {
    image: Arc<Decoded>,
    modified: Option<SystemTime>,
    used: u64,
}

struct Job {
    key: Key,
    shown: bool,
}

struct State {
    queue: VecDeque<Job>,
    running: Vec<Key>,
    cache: HashMap<Key, CacheEntry>,
    cache_bytes: u64,
    tick: u64,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    budget: u64,
    events: Sender<Loaded>,
}

/// The loader with its worker threads; dropping it stops them.
pub struct Loader {
    shared: Arc<Shared>,
    threads: Vec<thread::JoinHandle<()>>,
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Shared {
    fn evict(state: &mut State, budget: u64) {
        while state.cache_bytes > budget && !state.cache.is_empty() {
            let oldest = state
                .cache
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone());
            let Some(k) = oldest else { break };
            if let Some(e) = state.cache.remove(&k) {
                state.cache_bytes = state.cache_bytes.saturating_sub(e.image.memory());
            }
        }
    }

    fn work(self: &Arc<Self>) {
        loop {
            let job = {
                let mut st = lock(&self.state);
                loop {
                    if st.stop {
                        return;
                    }
                    if let Some(job) = st.queue.pop_front() {
                        st.running.push(job.key.clone());
                        break job;
                    }
                    st = self
                        .wake
                        .wait(st)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };
            let result = decode_file(&job.key.path, &job.key.options);
            let mtime = modified(&job.key.path);
            let result = match result {
                Ok(d) => {
                    let image = Arc::new(d);
                    let mut st = lock(&self.state);
                    st.tick += 1;
                    let used = st.tick;
                    st.cache_bytes += image.memory();
                    if let Some(old) = st.cache.insert(
                        job.key.clone(),
                        CacheEntry {
                            image: image.clone(),
                            modified: mtime,
                            used,
                        },
                    ) {
                        st.cache_bytes = st.cache_bytes.saturating_sub(old.image.memory());
                    }
                    Self::evict(&mut st, self.budget);
                    Ok(image)
                }
                Err(e) => Err(Arc::new(e)),
            };
            lock(&self.state).running.retain(|k| *k != job.key);
            self.events.send(Loaded {
                path: job.key.path,
                options: job.key.options,
                result,
                shown: job.shown,
            });
        }
    }
}

impl Loader {
    /// Starts `threads` workers (at least one) with a cache of
    /// `cache_budget` bytes of pixels.
    pub fn new(threads: usize, cache_budget: u64) -> io::Result<(Self, Events<Loaded>)> {
        let (tx, rx) = queue::channel()?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                running: Vec::new(),
                cache: HashMap::new(),
                cache_bytes: 0,
                tick: 0,
                stop: false,
            }),
            wake: Condvar::new(),
            budget: cache_budget,
            events: tx,
        });
        let mut handles = Vec::new();
        for i in 0..threads.max(1) {
            let s = shared.clone();
            handles.push(
                thread::Builder::new()
                    .name(format!("imageview-{i}"))
                    .spawn(move || s.work())?,
            );
        }
        Ok((
            Self {
                shared,
                threads: handles,
            },
            rx,
        ))
    }

    /// A cached image that is still current on disk.
    pub fn cached(&self, path: &Path, options: &DecodeOptions) -> Option<Arc<Decoded>> {
        let key = Key {
            path: path.to_path_buf(),
            options: *options,
        };
        let mtime = modified(path);
        let mut st = lock(&self.shared.state);
        st.tick += 1;
        let tick = st.tick;
        let stale = match st.cache.get_mut(&key) {
            Some(e) if e.modified == mtime => {
                e.used = tick;
                return Some(e.image.clone());
            }
            Some(_) => true,
            None => false,
        };
        if stale {
            if let Some(e) = st.cache.remove(&key) {
                st.cache_bytes = st.cache_bytes.saturating_sub(e.image.memory());
            }
        }
        None
    }

    fn enqueue(&self, st: &mut State, key: Key, shown: bool) -> bool {
        if st.running.contains(&key) || st.queue.iter().any(|j| j.key == key) {
            return false;
        }
        if shown {
            st.queue.push_front(Job { key, shown });
        } else {
            st.queue.push_back(Job { key, shown });
        }
        true
    }

    /// Requests the image to show now. Cached images are answered at once
    /// through the event queue; all queued work is replaced.
    pub fn show(&self, path: &Path, options: &DecodeOptions) {
        if let Some(image) = self.cached(path, options) {
            self.shared.events.send(Loaded {
                path: path.to_path_buf(),
                options: *options,
                result: Ok(image),
                shown: true,
            });
            lock(&self.shared.state).queue.clear();
            return;
        }
        let mut st = lock(&self.shared.state);
        st.queue.clear();
        let key = Key {
            path: path.to_path_buf(),
            options: *options,
        };
        if self.enqueue(&mut st, key, true) {
            self.shared.wake.notify_one();
        }
    }

    /// Queues images to decode ahead, nearest first, replacing earlier
    /// preloads. Cached ones are skipped.
    pub fn preload(&self, paths: &[&Path], options: &DecodeOptions) {
        let wanted: Vec<&Path> = paths
            .iter()
            .copied()
            .filter(|p| self.cached(p, options).is_none())
            .collect();
        let mut st = lock(&self.shared.state);
        st.queue.retain(|j| j.shown);
        for p in wanted {
            let key = Key {
                path: p.to_path_buf(),
                options: *options,
            };
            self.enqueue(&mut st, key, false);
        }
        drop(st);
        self.shared.wake.notify_all();
    }

    /// Drops queued work that has not started.
    pub fn cancel_pending(&self) {
        lock(&self.shared.state).queue.clear();
    }

    /// Forgets a file (after it was edited or deleted).
    pub fn forget(&self, path: &Path) {
        let mut st = lock(&self.shared.state);
        let keys: Vec<Key> = st
            .cache
            .keys()
            .filter(|k| k.path == path)
            .cloned()
            .collect();
        for k in keys {
            if let Some(e) = st.cache.remove(&k) {
                st.cache_bytes = st.cache_bytes.saturating_sub(e.image.memory());
            }
        }
    }

    /// Bytes of pixels in the cache.
    pub fn cache_bytes(&self) -> u64 {
        lock(&self.shared.state).cache_bytes
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        lock(&self.shared.state).stop = true;
        self.shared.wake.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

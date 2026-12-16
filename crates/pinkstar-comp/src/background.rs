// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Desktop background of every output.
//!
//! Which picture is shown is decided by `pinkstar_settings::background`: one
//! start of the compositor counts as one login of the rotation. This module
//! only turns that decision into one scaled buffer per output.
//!
//! Decoding and scaling run on a worker thread so neither the start nor a
//! change ever blocks the event loop. The worker begins decoding the most
//! likely picture right at start, overlapping with the GPU and display
//! set-up; finished buffers come back through a calloop channel and trigger
//! a redraw of their output. Until then an output keeps showing its previous
//! buffer (a new output the gradient), so a change never flashes.
//!
//! `background.toml` is watched; changes apply live.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

use image::RgbaImage;
use pinkstar_settings::background::render::{render, DecodeCache};
use pinkstar_settings::background::{
    self as bg, choose_after_change, choose_at_login, choose_next, default_dirs, load_state,
    save_state, state_path, system_rng, Catalog, Choice, RotationState, Source,
};
use pinkstar_settings::{BackgroundSettings, Store};
use pinkstar_xdg::BaseDirs;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::reexports::calloop::channel::{self, Channel, Event as ChannelEvent};
use smithay::reexports::calloop::LoopHandle;
use smithay::utils::{Rectangle, Transform};
use tracing::{debug, info, warn};

use crate::state::Comp;

/// Aspect ratio guessed for the picture decoded ahead of the first output.
const LIKELY_ASPECT: f64 = 16.0 / 9.0;

enum Job {
    /// Decode a picture ahead of time and keep it for the next renders.
    Prefetch(PathBuf),
    Render {
        ticket: u64,
        output: String,
        source: Source,
        fallback: Source,
        size: (u32, u32),
    },
}

struct Done {
    ticket: u64,
    output: String,
    image: RgbaImage,
}

struct Shown {
    source: Source,
    size: (u32, u32),
    buffer: MemoryRenderBuffer,
    pixels: (i32, i32),
}

#[derive(Default)]
struct Slot {
    shown: Option<Shown>,
    /// Ticket, source and size of the job in flight.
    pending: Option<(u64, Source, (u32, u32))>,
    /// The picture shown before, fading out over the new one.
    fading: Option<(MemoryRenderBuffer, (i32, i32), crate::anim::Animation)>,
}

/// How long a new background fades in over the old one.
const FADE_MS: u64 = 300;

pub struct Background {
    store: Store,
    settings: bg::Background,
    catalog: Catalog,
    state: RotationState,
    state_path: PathBuf,
    /// Headless runs (tests, screenshots) are no login: they read the
    /// rotation state but never advance it.
    persist: bool,
    choice: Choice,
    /// The desktop is shown on a wireless display.
    presenting: bool,
    slots: HashMap<String, Slot>,
    jobs: Option<mpsc::Sender<Job>>,
    next_ticket: u64,
}

fn worker(jobs: mpsc::Receiver<Job>, done: channel::Sender<Done>) {
    let mut cache = DecodeCache::default();
    while let Ok(first) = jobs.recv() {
        let mut batch = vec![first];
        batch.extend(jobs.try_iter());
        let batch = newest_per_output(batch);
        let mut rendered = false;
        for job in batch {
            let started = std::time::Instant::now();
            match job {
                Job::Prefetch(path) => {
                    if let Err(e) = cache.get(&path) {
                        debug!("background prefetch: {e}");
                    }
                }
                Job::Render {
                    ticket,
                    output,
                    source,
                    fallback,
                    size,
                } => {
                    rendered = true;
                    let image = render(&source, size, &mut cache).or_else(|e| {
                        warn!("cannot show background: {e}");
                        render(&fallback, size, &mut cache)
                    });
                    debug!(
                        output = %output,
                        ticket,
                        ms = started.elapsed().as_millis() as u64,
                        "background decoded and scaled"
                    );
                    match image {
                        Ok(image) => {
                            if done
                                .send(Done {
                                    ticket,
                                    output,
                                    image,
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                        Err(e) => warn!("background fallback failed: {e}"),
                    }
                }
            }
        }
        // Keep the decoded picture while more outputs may follow in the same
        // burst, then give the memory back.
        if rendered {
            cache.clear();
            release_freed_memory();
        }
    }
}

/// Drop render jobs that a later job for the same output replaced: when
/// pictures are picked in quick succession only the last one is worth the
/// work.
fn newest_per_output(batch: Vec<Job>) -> Vec<Job> {
    let latest: HashMap<String, u64> = batch
        .iter()
        .filter_map(|job| match job {
            Job::Render { ticket, output, .. } => Some((output.clone(), *ticket)),
            Job::Prefetch(_) => None,
        })
        .fold(HashMap::new(), |mut latest, (output, ticket)| {
            let newest = latest.entry(output).or_insert(ticket);
            *newest = (*newest).max(ticket);
            latest
        });
    batch
        .into_iter()
        .filter(|job| match job {
            Job::Render { ticket, output, .. } => latest.get(output) == Some(ticket),
            Job::Prefetch(_) => true,
        })
        .collect()
}

extern "C" {
    /// glibc: hand free heap memory of all arenas back to the kernel.
    fn malloc_trim(pad: usize) -> i32;
}

/// Freeing the decoded picture raises glibc's dynamic mmap threshold, so the
/// following scaling buffers land on the heap and stay resident after they
/// are freed (measured: 6 MiB more RSS at 1920 x 1080). Trimming once after
/// each batch returns them.
fn release_freed_memory() {
    // SAFETY: malloc_trim takes no pointers, only inspects the allocator's
    // own state under its locks and is safe to call from any thread.
    unsafe {
        malloc_trim(0);
    }
}

fn to_buffer(image: &RgbaImage) -> (MemoryRenderBuffer, (i32, i32)) {
    let pixels = (image.width() as i32, image.height() as i32);
    let buffer = MemoryRenderBuffer::from_slice(
        image.as_raw(),
        Fourcc::Abgr8888,
        pixels,
        1,
        Transform::Normal,
        Some(vec![Rectangle::from_size(pixels.into())]),
    );
    (buffer, pixels)
}

impl Background {
    /// Pick the background of this login and start decoding it.
    pub fn new(lh: &LoopHandle<'static, Comp>, persist: bool) -> Self {
        let base = BaseDirs::from_process();
        let store = Store::from_base(&base);
        let loaded = store.load::<BackgroundSettings>();
        for w in &loaded.warnings {
            warn!("settings: {w}");
        }
        let settings = loaded.value.background;
        let state_path = state_path(&base);
        let (state, warnings) = load_state(&state_path);
        for w in &warnings {
            warn!("settings: {w}");
        }
        let catalog = Catalog::scan(&default_dirs(&base));
        let (choice, state) = choose_at_login(&settings, &catalog, &state, &mut system_rng);
        let mut this = Self {
            store,
            settings,
            catalog,
            state,
            state_path,
            persist,
            choice,
            presenting: false,
            slots: HashMap::new(),
            jobs: None,
            next_ticket: 1,
        };
        this.save_state();
        info!(choice = ?this.choice, pictures = this.catalog.images().len(), "background");
        this.start_worker(lh);
        if let Source::Image { path, .. } = this.source(LIKELY_ASPECT) {
            this.submit(Job::Prefetch(path));
        }
        this
    }

    fn start_worker(&mut self, lh: &LoopHandle<'static, Comp>) {
        let (done_tx, done_rx): (channel::Sender<Done>, Channel<Done>) = channel::channel();
        let (job_tx, job_rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("background".into())
            .spawn(move || worker(job_rx, done_tx));
        if let Err(e) = spawned {
            warn!("cannot start the background thread, showing none: {e}");
            return;
        }
        let inserted = lh.insert_source(done_rx, |event, _, comp| {
            if let ChannelEvent::Msg(done) = event {
                comp.background_done(done);
            }
        });
        match inserted {
            Ok(_) => self.jobs = Some(job_tx),
            Err(e) => warn!("cannot receive backgrounds: {e}"),
        }
    }

    fn save_state(&self) {
        if !self.persist {
            return;
        }
        if let Err(e) = save_state(&self.state_path, &self.state) {
            warn!(path = %self.state_path.display(), "cannot save the background state: {e}");
        }
    }

    fn source(&self, aspect: f64) -> Source {
        if self.presenting && self.settings.neutral_on_display {
            let neutral = Choice::Rotation(bg::NEUTRAL_GROUP.into());
            return neutral.source(&self.settings, &self.catalog, aspect);
        }
        self.choice.source(&self.settings, &self.catalog, aspect)
    }

    /// Whether the desktop is shown to others. The own picture leaves at
    /// once: not even its fading out may be seen there.
    fn set_presenting(&mut self, on: bool) -> bool {
        if self.presenting == on {
            return false;
        }
        self.presenting = on;
        if on && self.settings.neutral_on_display {
            self.slots.clear();
        }
        true
    }

    fn submit(&mut self, job: Job) {
        let sent = self.jobs.as_ref().is_some_and(|tx| tx.send(job).is_ok());
        if !sent {
            self.jobs = None;
        }
    }

    fn apply(&mut self, choice: Choice, state: RotationState) {
        let state_changed = state != self.state;
        self.choice = choice;
        self.state = state;
        if state_changed {
            self.save_state();
        }
        info!(choice = ?self.choice, "background changed");
    }

    /// Re-read `background.toml` and the picture folders.
    pub fn reload(&mut self) {
        let loaded = self.store.load::<BackgroundSettings>();
        for w in &loaded.warnings {
            warn!("settings: {w}");
        }
        let base = BaseDirs::from_process();
        self.catalog = Catalog::scan(&default_dirs(&base));
        let new = loaded.value.background;
        let (choice, state) = choose_after_change(
            &self.settings,
            &new,
            &self.choice,
            &self.catalog,
            &self.state,
            &mut system_rng,
        );
        self.settings = new;
        if choice != self.choice || state != self.state {
            self.apply(choice, state);
        }
    }

    /// Next picture of the rotation; switches the rotation on if needed.
    pub fn advance(&mut self) -> Result<(), String> {
        if self.settings.mode != bg::Mode::Rotate {
            let saved = self
                .store
                .update::<BackgroundSettings>(|s| s.background.mode = bg::Mode::Rotate)
                .map_err(|e| format!("cannot save background.toml: {e}"))?;
            self.settings = saved.background;
        }
        self.catalog = Catalog::scan(&default_dirs(&BaseDirs::from_process()));
        let (choice, state) =
            choose_next(&self.settings, &self.catalog, &self.state, &mut system_rng);
        self.apply(choice, state);
        Ok(())
    }

    /// Show `path` until the rotation is switched on again.
    pub fn set(&mut self, path: &str) -> Result<(), String> {
        let path = std::fs::canonicalize(path).map_err(|e| format!("{path}: {e}"))?;
        image::image_dimensions(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let text = path
            .to_str()
            .ok_or_else(|| format!("{}: path is not UTF-8", path.display()))?
            .to_owned();
        let saved = self
            .store
            .update::<BackgroundSettings>(|s| {
                s.background.mode = bg::Mode::Image;
                s.background.image = text;
            })
            .map_err(|e| format!("cannot save background.toml: {e}"))?;
        self.settings = saved.background;
        self.apply(Choice::Fixed(path), self.state.clone());
        Ok(())
    }

    /// Buffer for an output of `size` physical pixels and its pixel size.
    /// The buffer must be drawn stretched over the whole output. While a new
    /// buffer is being prepared the previous one is returned.
    pub fn buffer(
        &mut self,
        output: &str,
        size: (u32, u32),
    ) -> Option<(MemoryRenderBuffer, (i32, i32))> {
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let want = self.source(f64::from(size.0) / f64::from(size.1));
        let fallback = self.settings.fallback();
        let slot = self.slots.entry(output.to_owned()).or_default();
        if slot.shown.is_none() {
            // A new output shows the gradient at once while its picture is
            // prepared; plain fills are cheap enough for the event loop.
            if let Ok(image) = render(&fallback, size, &mut DecodeCache::default()) {
                let (buffer, pixels) = to_buffer(&image);
                slot.shown = Some(Shown {
                    source: fallback.clone(),
                    size,
                    buffer,
                    pixels,
                });
            }
        }
        let current = slot.shown.as_ref().map(|s| (s.buffer.clone(), s.pixels));
        if slot
            .shown
            .as_ref()
            .is_some_and(|s| s.source == want && s.size == size)
        {
            return current;
        }
        if slot
            .pending
            .as_ref()
            .is_some_and(|(_, source, pending_size)| *source == want && *pending_size == size)
        {
            return current;
        }
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        slot.pending = Some((ticket, want.clone(), size));
        debug!(output, ticket, ?size, "background buffer requested");
        self.submit(Job::Render {
            ticket,
            output: output.to_owned(),
            source: want,
            fallback,
            size,
        });
        current
    }

    /// The previous picture of an output and its opacity while the new one
    /// fades in; it is drawn above the new one.
    pub fn fading(&mut self, output: &str) -> Option<(MemoryRenderBuffer, (i32, i32), f32)> {
        let slot = self.slots.get_mut(output)?;
        if slot.fading.as_ref().is_some_and(|(_, _, a)| a.finished()) {
            slot.fading = None;
        }
        slot.fading
            .as_ref()
            .map(|(buffer, pixels, anim)| (buffer.clone(), *pixels, 1.0 - anim.progress() as f32))
    }

    /// Whether a fade between two pictures runs on an output.
    pub fn is_fading(&self, output: &str) -> bool {
        self.slots
            .get(output)
            .and_then(|s| s.fading.as_ref())
            .is_some_and(|(_, _, a)| !a.finished())
    }

    /// Forget the buffer of an output that went away.
    pub fn forget(&mut self, output: &str) {
        self.slots.remove(output);
    }

    /// Take a finished buffer; returns whether it belongs on screen.
    fn finish(&mut self, done: Done) -> bool {
        let Some(slot) = self.slots.get_mut(&done.output) else {
            return false;
        };
        let Some((ticket, source, size)) = slot.pending.take() else {
            return false;
        };
        if ticket != done.ticket {
            // An older job; the newer one is still running.
            slot.pending = Some((ticket, source, size));
            return false;
        }
        let (buffer, pixels) = to_buffer(&done.image);
        let old = slot.shown.replace(Shown {
            source,
            size,
            buffer,
            pixels,
        });
        slot.fading = old.map(|o| (o.buffer, o.pixels, crate::anim::Animation::new(FADE_MS)));
        true
    }
}

impl Comp {
    fn background_done(&mut self, done: Done) {
        let output = done.output.clone();
        debug!(output = %output, ticket = done.ticket, "background buffer ready");
        if self.background.finish(done) {
            if let Some(o) = self.output_by_name(&output) {
                crate::backend::queue_redraw(self, &o);
            }
        }
    }

    /// Start preparing the background of a new output before its first
    /// frame, which may come late when nothing else is on screen.
    pub fn prepare_background(&mut self, output: &smithay::output::Output) {
        let size = crate::render::output_physical_size(output);
        let _ = self
            .background
            .buffer(&output.name(), (size.w.max(0) as u32, size.h.max(0) as u32));
    }

    /// Follows the IPC connections that show the desktop elsewhere.
    pub fn update_presenting(&mut self) {
        let on = self.ipc.presents();
        if self.background.set_presenting(on) {
            crate::backend::queue_redraw_all(self);
        }
    }

    /// IPC and key binding action `background-next`.
    pub fn background_next(&mut self) -> Result<(), String> {
        self.background.advance()?;
        crate::backend::queue_redraw_all(self);
        Ok(())
    }

    /// IPC and key binding action `background-set <path>`.
    pub fn background_set(&mut self, path: &str) -> Result<(), String> {
        self.background.set(path)?;
        crate::backend::queue_redraw_all(self);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_job_per_output_is_rendered() {
        let black = bg::Background::default().fallback();
        let job = |ticket, output: &str| Job::Render {
            ticket,
            output: output.to_owned(),
            source: black.clone(),
            fallback: black.clone(),
            size: (4, 4),
        };
        let batch = vec![
            job(1, "A"),
            Job::Prefetch(PathBuf::from("x")),
            job(2, "B"),
            job(3, "A"),
        ];
        let kept: Vec<Option<u64>> = newest_per_output(batch)
            .iter()
            .map(|j| match j {
                Job::Render { ticket, .. } => Some(*ticket),
                Job::Prefetch(_) => None,
            })
            .collect();
        assert_eq!(kept, vec![None, Some(2), Some(3)]);
    }
}

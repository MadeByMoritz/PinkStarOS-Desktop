// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Frame timing statistics, logged after every burst of frames.
//!
//! A burst is a run of consecutive VBlanks (an animation, a drag, a client
//! that redraws). When the output goes idle the burst is summarised in the
//! log: frame count, slowest render, longest VBlank interval and how many
//! VBlanks were missed. This is how jank is measured instead of guessed.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tracing::{debug, info};

#[derive(Debug, Default, Clone)]
struct Burst {
    last_vblank: Option<Instant>,
    frames: u32,
    missed: u32,
    max_interval: Duration,
    max_render: Duration,
    total_render: Duration,
    renders: u32,
}

#[derive(Debug, Default)]
pub struct FrameStats {
    bursts: HashMap<String, Burst>,
}

impl FrameStats {
    pub fn rendered(&mut self, output: &str, took: Duration) {
        let b = self.bursts.entry(output.to_owned()).or_default();
        b.renders += 1;
        b.total_render += took;
        b.max_render = b.max_render.max(took);
    }

    /// A frame reached the screen. While an animation runs every refresh
    /// must bring a frame; intervals longer than 1.5 refresh periods then
    /// count as missed VBlanks. Outside animations a gap only means nothing
    /// changed.
    pub fn vblank(&mut self, output: &str, refresh: Duration, animating: bool) {
        let now = Instant::now();
        let b = self.bursts.entry(output.to_owned()).or_default();
        if let Some(last) = b.last_vblank {
            let interval = now.duration_since(last);
            // A gap of several frames means the burst ended earlier.
            if interval > refresh * 6 {
                Self::report(output, b);
                *b = Burst::default();
            } else {
                b.max_interval = b.max_interval.max(interval);
                if animating && interval > refresh * 3 / 2 {
                    debug!(
                        output,
                        interval_ms = format!("{:.1}", interval.as_secs_f64() * 1000.0),
                        "missed vblank"
                    );
                    b.missed += (interval.as_secs_f64() / refresh.as_secs_f64()).round() as u32 - 1;
                }
            }
        }
        b.frames += 1;
        b.last_vblank = Some(now);
    }

    fn report(output: &str, b: &Burst) {
        if b.frames < 3 {
            return;
        }
        let avg = b
            .total_render
            .checked_div(b.renders.max(1))
            .unwrap_or_default();
        if b.missed == 0 {
            debug!(
                output,
                frames = b.frames,
                max_render_ms = format!("{:.2}", b.max_render.as_secs_f64() * 1000.0),
                avg_render_ms = format!("{:.2}", avg.as_secs_f64() * 1000.0),
                "frame burst"
            );
            return;
        }
        info!(
            output,
            frames = b.frames,
            missed = b.missed,
            max_interval_ms = format!("{:.1}", b.max_interval.as_secs_f64() * 1000.0),
            max_render_ms = format!("{:.2}", b.max_render.as_secs_f64() * 1000.0),
            avg_render_ms = format!("{:.2}", avg.as_secs_f64() * 1000.0),
            "frame burst"
        );
    }
}

/// Log work on the main thread that took longer than 2 ms.
pub fn slow(what: &str, started: Instant) {
    let took = started.elapsed();
    if took > Duration::from_millis(2) {
        debug!(
            what,
            ms = format!("{:.2}", took.as_secs_f64() * 1000.0),
            "slow main thread work"
        );
    }
}

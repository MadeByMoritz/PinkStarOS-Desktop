// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Memory and swap from `/proc/meminfo`, load from `/proc/loadavg`, uptime
//! from `/proc/uptime`.

use std::time::Duration;

use crate::parse::{fields, keyed_number, u64_of};

/// Memory and swap, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// Usable RAM.
    pub total: u64,
    /// Estimate of memory available for new programs without swapping
    /// (`MemAvailable`).
    pub available: u64,
    /// `total - available`: what programs really occupy. Caches that the
    /// kernel can drop are not counted, the same view as `free`'s
    /// "available" column.
    pub used: u64,
    /// Completely unused.
    pub free: u64,
    /// Block device buffers.
    pub buffers: u64,
    /// Page cache plus reclaimable slab, minus shared memory.
    pub cached: u64,
    /// tmpfs and shared memory.
    pub shared: u64,
    /// Swap size.
    pub swap_total: u64,
    /// Swap in use.
    pub swap_used: u64,
}

impl Memory {
    /// Parses `/proc/meminfo`. Kernels before 3.14 lack `MemAvailable`; the
    /// estimate then falls back to free + buffers + cache.
    pub(crate) fn parse(buf: &[u8]) -> Self {
        let kib = |key: &[u8]| keyed_number(buf, key).unwrap_or(0).saturating_mul(1024);
        let total = kib(b"MemTotal");
        let free = kib(b"MemFree");
        let buffers = kib(b"Buffers");
        let shared = kib(b"Shmem");
        let cached = (kib(b"Cached") + kib(b"SReclaimable")).saturating_sub(shared);
        let available = keyed_number(buf, b"MemAvailable")
            .map(|v| v.saturating_mul(1024))
            .unwrap_or(free + buffers + cached)
            .min(total);
        let swap_total = kib(b"SwapTotal");
        let swap_free = kib(b"SwapFree");
        Self {
            total,
            available,
            used: total - available,
            free,
            buffers,
            cached,
            shared,
            swap_total,
            swap_used: swap_total.saturating_sub(swap_free),
        }
    }
}

/// System load.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// Average of runnable tasks over one minute.
    pub one: f32,
    /// Over five minutes.
    pub five: f32,
    /// Over fifteen minutes.
    pub fifteen: f32,
    /// Tasks (threads) in the system.
    pub tasks: u32,
}

impl Load {
    pub(crate) fn parse(buf: &[u8]) -> Self {
        let mut cols = fields(buf);
        let mut avg = || {
            cols.next()
                .and_then(|c| std::str::from_utf8(c).ok())
                .and_then(|c| c.parse::<f32>().ok())
                .unwrap_or(0.0)
        };
        let (one, five, fifteen) = (avg(), avg(), avg());
        let tasks = cols
            .next()
            .and_then(|c| c.split(|&b| b == b'/').nth(1))
            .and_then(u64_of)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        Self {
            one,
            five,
            fifteen,
            tasks,
        }
    }
}

/// Parses the first number of `/proc/uptime` (seconds with two decimals).
pub(crate) fn parse_uptime(buf: &[u8]) -> Duration {
    fields(buf)
        .next()
        .and_then(|c| std::str::from_utf8(c).ok())
        .and_then(|c| c.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(Duration::from_secs_f64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo() {
        let m = Memory::parse(
            b"MemTotal:       1000 kB\nMemFree:  100 kB\nMemAvailable:  600 kB\nBuffers: 50 kB\n\
Cached: 400 kB\nSwapCached: 0 kB\nShmem: 20 kB\nSReclaimable: 30 kB\nSwapTotal: 200 kB\nSwapFree: 150 kB\n",
        );
        assert_eq!(m.total, 1_024_000);
        assert_eq!(m.available, 614_400);
        assert_eq!(m.used, 1_024_000 - 614_400);
        assert_eq!(m.cached, (400 + 30 - 20) * 1024);
        assert_eq!(m.swap_used, 50 * 1024);
    }

    #[test]
    fn meminfo_without_available() {
        let m =
            Memory::parse(b"MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 100 kB\n");
        assert_eq!(m.available, 250 * 1024);
        assert_eq!(m.swap_total, 0);
    }

    #[test]
    fn loadavg_and_uptime() {
        let l = Load::parse(b"0.52 0.58 0.59 2/1023 12345\n");
        assert!((l.one - 0.52).abs() < 1e-6);
        assert!((l.fifteen - 0.59).abs() < 1e-6);
        assert_eq!(l.tasks, 1023);
        assert_eq!(
            parse_uptime(b"3600.25 7000.00\n"),
            Duration::from_millis(3_600_250)
        );
        assert_eq!(parse_uptime(b"garbage"), Duration::ZERO);
    }
}

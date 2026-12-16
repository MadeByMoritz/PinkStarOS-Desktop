// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Throughput and memory of the emulation core.
//!
//! ```text
//! cargo run --release -p pinkstar-term --example bench [MEGABYTES]
//! ```
//!
//! Feeds generated output (plain text, coloured text, UTF-8 with wide
//! characters and emoji, full-screen redraws with cursor movement, scroll
//! regions) in 64 KiB chunks to a 200x50 terminal with 10 000 lines of
//! scrollback, then reports MB/s, memory with a full scrollback and the
//! time to reflow it.

use std::time::Instant;

use pinkstar_term::{Config, Size, Terminal};

/// Deterministic xorshift generator, so every run measures the same data.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const WORDS: &[&str] = &[
    "terminal",
    "render",
    "src/main.rs",
    "cargo",
    "build",
    "warning:",
    "error",
    "Compiling",
    "the",
    "a",
    "of",
    "pinkstar",
    "0x7ffe",
    "12345",
    "--release",
    "fn",
    "let",
    "mut",
    "=>",
    "{",
    "}",
    "drwxr-xr-x",
    "moritz",
];

fn plain_line(rng: &mut Rng, out: &mut Vec<u8>) {
    let n = 4 + rng.below(16);
    for i in 0..n {
        if i > 0 {
            out.push(b' ');
        }
        out.extend_from_slice(WORDS[rng.below(WORDS.len() as u64) as usize].as_bytes());
    }
    out.extend_from_slice(b"\r\n");
}

fn colored_line(rng: &mut Rng, out: &mut Vec<u8>) {
    let n = 3 + rng.below(10);
    for _ in 0..n {
        match rng.below(4) {
            0 => out.extend_from_slice(format!("\x1b[{}m", 31 + rng.below(7)).as_bytes()),
            1 => out.extend_from_slice(format!("\x1b[1;38;5;{}m", rng.below(256)).as_bytes()),
            2 => out.extend_from_slice(
                format!(
                    "\x1b[38;2;{};{};{}m",
                    rng.below(256),
                    rng.below(256),
                    rng.below(256)
                )
                .as_bytes(),
            ),
            _ => out.extend_from_slice(b"\x1b[0m"),
        }
        out.extend_from_slice(WORDS[rng.below(WORDS.len() as u64) as usize].as_bytes());
        out.push(b' ');
    }
    out.extend_from_slice(b"\x1b[0m\r\n");
}

fn unicode_line(rng: &mut Rng, out: &mut Vec<u8>) {
    const U: &[&str] = &[
        "Grüße ",
        "äöü ß ",
        "漢字かな ",
        "😀 ",
        "👩\u{200D}💻 ",
        "e\u{301} ",
        "│─┼ ",
        "→ ✓ ",
    ];
    for _ in 0..(4 + rng.below(12)) {
        out.extend_from_slice(U[rng.below(U.len() as u64) as usize].as_bytes());
    }
    out.extend_from_slice(b"\r\n");
}

fn redraw(rng: &mut Rng, out: &mut Vec<u8>) {
    // A full-screen program repainting a few lines (like vim or htop).
    for _ in 0..(5 + rng.below(20)) {
        let row = 1 + rng.below(50);
        out.extend_from_slice(format!("\x1b[{row};1H\x1b[K\x1b[7m{:>5}\x1b[27m ", row).as_bytes());
        plain_line(rng, out);
    }
    out.extend_from_slice(b"\x1b[5;40r\x1b[40;1H\n\n\x1b[r\x1b[50;1H");
}

fn generate(mb: usize) -> Vec<u8> {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut out = Vec::with_capacity(mb * 1024 * 1024 + 4096);
    while out.len() < mb * 1024 * 1024 {
        match rng.below(10) {
            0..=4 => plain_line(&mut rng, &mut out),
            5..=6 => colored_line(&mut rng, &mut out),
            7..=8 => unicode_line(&mut rng, &mut out),
            _ => redraw(&mut rng, &mut out),
        }
    }
    out
}

fn ascii_only(mb: usize) -> Vec<u8> {
    let line = b"The quick brown fox jumps over the lazy dog 0123456789 abcdefghijklmnopqrstuvwxyz ABCDEFGH\r\n";
    let mut out = Vec::with_capacity(mb * 1024 * 1024 + line.len());
    while out.len() < mb * 1024 * 1024 {
        out.extend_from_slice(line);
    }
    out
}

/// CPU time of this thread: on a busy machine wall time would mostly
/// measure the other processes.
fn cpu_seconds() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec passed by pointer.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    if rc != 0 {
        return 0.0;
    }
    ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9
}

/// Feeds `data` three times into fresh terminals and reports the best run.
fn run(name: &str, data: &[u8]) -> Terminal {
    let mut best = f64::MAX;
    let mut last = None;
    for _ in 0..3 {
        let mut t = Terminal::new(Config::default(), Size::new(200, 50));
        let start = cpu_seconds();
        for chunk in data.chunks(64 * 1024) {
            t.feed(chunk);
            // A frontend takes damage after every read; include that cost.
            let _ = t.take_damage();
        }
        best = best.min(cpu_seconds() - start);
        last = Some(t);
    }
    let mb = data.len() as f64 / (1024.0 * 1024.0);
    println!(
        "{name:<28} {mb:7.1} MiB in {best:6.3} s CPU = {:7.1} MiB/s",
        mb / best
    );
    last.unwrap_or_else(|| Terminal::new(Config::default(), Size::new(200, 50)))
}

fn rss_kib() -> Option<u64> {
    // The kernel's documented status file: "VmRSS:   1234 kB".
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn main() {
    let mb: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(100);
    println!("generating {mb} MiB of test data ...");
    let mixed = generate(mb);
    // `bench N mixed` feeds only the mixed data once, for profilers.
    if std::env::args().nth(2).as_deref() == Some("mixed") {
        let mut t = Terminal::new(Config::default(), Size::new(200, 50));
        for chunk in mixed.chunks(64 * 1024) {
            t.feed(chunk);
            let _ = t.take_damage();
        }
        println!("fed {} lines of history", t.history_len());
        return;
    }
    let ascii = ascii_only(mb);
    let before = rss_kib().unwrap_or(0);
    let mixed_t = run("mixed output", &mixed);
    let mut t = run("plain ASCII lines", &ascii);
    println!(
        "scrollback {} lines (200 columns), terminal memory {:.1} MiB",
        t.history_len(),
        t.memory_bytes() as f64 / (1024.0 * 1024.0)
    );
    println!(
        "mixed scrollback {} lines, terminal memory {:.1} MiB",
        mixed_t.history_len(),
        mixed_t.memory_bytes() as f64 / (1024.0 * 1024.0)
    );
    if let Some(after) = rss_kib() {
        println!(
            "process RSS grew by {:.1} MiB (including test data)",
            (after.saturating_sub(before)) as f64 / 1024.0
        );
    }
    let start = Instant::now();
    t.resize(Size::new(120, 50));
    let narrow = start.elapsed();
    let start = Instant::now();
    t.resize(Size::new(200, 50));
    let wide = start.elapsed();
    println!(
        "reflow of {} lines: 200->120 columns {:.1} ms, back {:.1} ms",
        t.history_len() + 50,
        narrow.as_secs_f64() * 1000.0,
        wide.as_secs_f64() * 1000.0
    );
    let start = Instant::now();
    let hit = t.search("nothing-like-this", None, true, false);
    println!(
        "search through the scrollback without hit: {:.1} ms ({})",
        start.elapsed().as_secs_f64() * 1000.0,
        hit.is_some()
    );
}

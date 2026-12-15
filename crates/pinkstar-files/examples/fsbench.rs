// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Measures reading a folder with many files and copying a large file.
//!
//! Usage: `cargo run --release -p pinkstar-files --example fsbench -- [DIR] [FILES] [MIB]`
//! Defaults: a temporary folder below `$TMPDIR`, 100 000 files, 1024 MiB.
//! Everything created is removed at the end.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use pinkstar_files::info::InfoOptions;
use pinkstar_files::jobs::{self, JobHandler, Progress};
use pinkstar_files::listing::{sort_files, DirLister, SortSpec};
use pinkstar_files::{CancelToken, OwnerCache};
use pinkstar_xdg::basedir::BaseDirs;
use pinkstar_xdg::mime::MimeDb;

struct Quiet;
impl JobHandler for Quiet {
    fn progress(&mut self, _p: &Progress) {}
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = match args.first() {
        Some(d) => PathBuf::from(d),
        None => std::env::temp_dir(),
    };
    let files: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(100_000);
    let mib: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1024);
    let work = root.join(format!("pinkstar-fsbench-{}", std::process::id()));
    fs::create_dir_all(&work)?;
    let result = run(&work, files, mib);
    let _ = fs::remove_dir_all(&work);
    result
}

fn run(work: &Path, files: usize, mib: usize) -> io::Result<()> {
    let many = work.join("many");
    fs::create_dir(&many)?;
    let t = Instant::now();
    let exts = ["txt", "png", "jpg", "rs", "pdf", "tar.gz", "md", ""];
    for i in 0..files {
        let ext = exts[i % exts.len()];
        let name = if ext.is_empty() {
            format!("file{i}")
        } else {
            format!("file{i}.{ext}")
        };
        fs::File::create(many.join(name))?;
    }
    println!("created {files} files in {:.2?}", t.elapsed());

    let db = Arc::new(MimeDb::load(&BaseDirs::from_process()));
    let owners = OwnerCache::new();
    // Drop the dentry cache effect as far as possible without root: the
    // numbers below are for a warm cache, which is the common case right
    // after a folder was opened once.
    let t = Instant::now();
    let mut lister = DirLister::open(&many, db.clone(), owners.clone(), InfoOptions::default())?;
    let mut all = Vec::with_capacity(files);
    let mut first_batch = None;
    while let Some(batch) = lister.next_batch(1000) {
        if first_batch.is_none() {
            first_batch = Some(t.elapsed());
        }
        all.extend(batch.entries);
    }
    let read = t.elapsed();
    let t = Instant::now();
    sort_files(&mut all, SortSpec::default());
    let sorted = t.elapsed();
    println!(
        "listed {} entries with metadata and MIME: first batch after {:.2?}, all after {:.2?}, natural sort {:.2?}",
        all.len(),
        first_batch.unwrap_or_default(),
        read,
        sorted
    );

    let big = work.join("big.bin");
    let t = Instant::now();
    {
        let mut f = io::BufWriter::new(fs::File::create(&big)?);
        let mut block = vec![0u8; 1 << 20];
        for i in 0..mib {
            // Non-zero, varying content so no layer can cheat with sparse
            // files or compression shortcuts.
            for (j, b) in block.iter_mut().enumerate() {
                *b = (i.wrapping_mul(31) ^ j.wrapping_mul(7)) as u8;
            }
            f.write_all(&block)?;
        }
        f.flush()?;
        f.get_ref().sync_all()?;
    }
    println!("wrote {mib} MiB test file in {:.2?}", t.elapsed());
    let dst = work.join("dst");
    fs::create_dir(&dst)?;
    let t = Instant::now();
    let report = jobs::copy(
        std::slice::from_ref(&big),
        &dst,
        &CancelToken::new(),
        &mut Quiet,
    );
    let copied = t.elapsed();
    let mb = report.done_bytes as f64 / (1024.0 * 1024.0);
    println!(
        "copied {:.0} MiB in {:.2?} ({:.0} MiB/s, errors: {})",
        mb,
        copied,
        mb / copied.as_secs_f64(),
        report.errors.len()
    );
    Ok(())
}

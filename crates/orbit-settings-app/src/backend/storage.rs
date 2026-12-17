// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What fills the drives and the home folder. Adding up a home folder takes
//! a while, so it runs on a thread of its own and can be stopped.

use std::collections::HashSet;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use orbit_files::cancel::CancelToken;
use orbit_files::trash::Trash;
use orbit_xdg::{BaseDirs, UserDir, UserDirs};

/// A mounted drive with a device behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub path: PathBuf,
    pub total: u64,
    /// What the user can still fill.
    pub free: u64,
}

impl Drive {
    /// The filled part from 0 to 1.
    pub fn filled(&self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        1.0 - self.free as f64 / self.total as f64
    }
}

/// A part of the home folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Documents,
    Pictures,
    Music,
    Videos,
    Download,
    Desktop,
    Trash,
    Cache,
    /// Hidden folders: settings and data of programs.
    Programs,
    Other,
}

/// Bytes a part takes; `path` is where it can be looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub part: Part,
    pub path: Option<PathBuf>,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub enum Order {
    Drives,
    /// Add up the home folder while the flag is set.
    Home(Arc<AtomicBool>),
    EmptyTrash,
    /// Small pictures of files, which come back by themselves.
    ClearPreviews,
}

#[derive(Debug, Clone)]
pub enum Answer {
    Drives(Vec<Drive>),
    Home(Vec<Share>),
    /// Something was removed, or why not.
    Cleared(Result<(), String>),
}

/// A field of `/proc/self/mounts` with its octal escapes decoded.
fn unescape(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let code = (b == b'\\')
            .then(|| field.get(i + 1..i + 4))
            .flatten()
            .and_then(|o| u8::from_str_radix(o, 8).ok());
        out.push(code.unwrap_or(b));
        i += if code.is_some() { 4 } else { 1 };
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

/// Mount points of real drives, each drive once at its shortest path.
fn mounted(text: &str) -> Vec<PathBuf> {
    let mut found: Vec<(&str, PathBuf)> = Vec::new();
    for line in text.lines() {
        let mut fields = line.split(' ');
        let (Some(source), Some(path)) = (fields.next(), fields.next()) else {
            continue;
        };
        // Loop devices hold packages and images, not data of the user.
        if !source.starts_with("/dev/") || source.starts_with("/dev/loop") {
            continue;
        }
        let path = unescape(path);
        if path.starts_with("/boot") || path.starts_with("/efi") {
            continue;
        }
        match found.iter_mut().find(|(s, _)| *s == source) {
            Some((_, old)) if path.as_os_str().len() < old.as_os_str().len() => *old = path,
            Some(_) => {}
            None => found.push((source, path)),
        }
    }
    let mut paths: Vec<PathBuf> = found.into_iter().map(|(_, p)| p).collect();
    paths.sort();
    paths
}

pub fn drives() -> Vec<Drive> {
    mounted(&fs::read_to_string("/proc/self/mounts").unwrap_or_default())
        .into_iter()
        .filter_map(|path| {
            let s = rustix::fs::statvfs(&path).ok()?;
            let total = s.f_blocks.saturating_mul(s.f_frsize);
            (total > 0).then(|| Drive {
                free: s.f_bavail.saturating_mul(s.f_frsize),
                total,
                path,
            })
        })
        .collect()
}

/// Adds up the space files take on the drive of the home folder.
struct Counter<'a> {
    on: &'a AtomicBool,
    device: u64,
    /// Files with several names count once.
    seen: HashSet<u64>,
}

impl Counter<'_> {
    /// Bytes below `path`, leaving out the folders in `skip`.
    fn bytes(&mut self, path: &Path, skip: &[&Path]) -> u64 {
        let mut sum = 0u64;
        let mut open = vec![path.to_path_buf()];
        while let Some(path) = open.pop() {
            if !self.on.load(Ordering::Relaxed) {
                return sum;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.dev() != self.device || skip.contains(&path.as_path()) {
                continue;
            }
            if meta.is_dir() {
                let entries = fs::read_dir(&path).into_iter().flatten().flatten();
                open.extend(entries.map(|e| e.path()));
            } else if meta.nlink() > 1 && !self.seen.insert(meta.ino()) {
                continue;
            }
            sum = sum.saturating_add(meta.blocks().saturating_mul(512));
        }
        sum
    }
}

/// The parts of the home folder, the largest first; `None` if stopped.
fn home(base: &BaseDirs, user_dirs: &UserDirs, on: &AtomicBool) -> Option<Vec<Share>> {
    let device = fs::metadata(&base.home).ok()?.dev();
    let mut counter = Counter {
        on,
        device,
        seen: HashSet::new(),
    };
    let mut parts: Vec<(Part, PathBuf)> = [
        (Part::Documents, UserDir::Documents),
        (Part::Pictures, UserDir::Pictures),
        (Part::Music, UserDir::Music),
        (Part::Videos, UserDir::Videos),
        (Part::Download, UserDir::Download),
        (Part::Desktop, UserDir::Desktop),
    ]
    .into_iter()
    .filter_map(|(part, dir)| Some((part, user_dirs.get(dir)?.to_path_buf())))
    // A folder that is missing in the settings of the user is the home.
    .filter(|(_, path)| *path != base.home && path.starts_with(&base.home))
    .collect();
    parts.push((Part::Trash, base.data_home.join("Trash")));
    parts.push((Part::Cache, base.cache_home.clone()));
    let taken: Vec<PathBuf> = parts.iter().map(|(_, p)| p.clone()).collect();
    let skip: Vec<&Path> = taken.iter().map(PathBuf::as_path).collect();

    let mut shares = Vec::new();
    for (part, path) in parts {
        let inner: Vec<&Path> = skip.iter().copied().filter(|p| *p != path).collect();
        shares.push(Share {
            part,
            bytes: counter.bytes(&path, &inner),
            path: Some(path),
        });
    }
    let (mut programs, mut other) = (0u64, 0u64);
    for entry in fs::read_dir(&base.home).ok()?.flatten() {
        let hidden = entry.file_name().as_encoded_bytes().starts_with(b".");
        let sum = if hidden { &mut programs } else { &mut other };
        *sum = sum.saturating_add(counter.bytes(&entry.path(), &skip));
    }
    for (part, bytes) in [(Part::Programs, programs), (Part::Other, other)] {
        shares.push(Share {
            part,
            path: None,
            bytes,
        });
    }
    shares.sort_by_key(|s| std::cmp::Reverse(s.bytes));
    on.load(Ordering::Relaxed).then_some(shares)
}

fn clear_previews(base: &BaseDirs) -> Result<(), String> {
    let dir = base.cache_home.join("thumbnails");
    match fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// Runs an order; only adding up the home folder leaves the thread.
pub fn run(order: Order, say: impl Fn(Answer) + Send + 'static) {
    let base = BaseDirs::from_process();
    match order {
        Order::Drives => say(Answer::Drives(drives())),
        Order::Home(on) => {
            let work = move || {
                let dirs = UserDirs::load(&base);
                if let Some(shares) = home(&base, &dirs, &on) {
                    say(Answer::Home(shares));
                }
            };
            let started = std::thread::Builder::new()
                .name("home-size".into())
                .spawn(work);
            if let Err(e) = started {
                tracing::warn!("home folder is not added up: {e}");
            }
        }
        Order::EmptyTrash => {
            let result = Trash::new(&base)
                .empty(&CancelToken::new())
                .map_err(|e| e.to_string());
            say(Answer::Cleared(result));
        }
        Order::ClearPreviews => say(Answer::Cleared(clear_previews(&base))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_drives_count_and_each_once() {
        let text = "/dev/sda2 / ext4 rw 0 0\n\
                    proc /proc proc rw 0 0\n\
                    /dev/sda2 /var/lib/docker ext4 rw 0 0\n\
                    /dev/sda1 /boot/efi vfat rw 0 0\n\
                    /dev/loop3 /snap/x squashfs ro 0 0\n\
                    /dev/sdb1 /media/kim/Mein\\040Stick exfat rw 0 0\n";
        assert_eq!(
            mounted(text),
            [PathBuf::from("/"), PathBuf::from("/media/kim/Mein Stick")]
        );
    }

    #[test]
    fn the_home_folder_is_split_without_counting_twice() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let home_dir = dir.path();
        let write = |path: &str, size: usize| {
            let path = home_dir.join(path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{e}"));
            }
            fs::write(path, vec![1u8; size]).unwrap_or_else(|e| panic!("{e}"));
        };
        write("Bilder/a.png", 40_000);
        write(".cache/thumbnails/x", 20_000);
        write(".local/share/Trash/files/t", 60_000);
        write(".config/app/c", 8_000);
        write("loose", 12_000);
        write(".config/user-dirs.dirs", 0);
        fs::write(
            home_dir.join(".config/user-dirs.dirs"),
            "XDG_PICTURES_DIR=\"$HOME/Bilder\"\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let _ = fs::hard_link(home_dir.join("Bilder/a.png"), home_dir.join("again.png"));
        let env = orbit_xdg::Env::from_pairs([("HOME", home_dir)]);
        let base = BaseDirs::from_env(&env);
        let dirs = UserDirs::load(&base);
        let on = AtomicBool::new(true);
        let shares = home(&base, &dirs, &on).unwrap_or_default();
        let of = |part| {
            shares
                .iter()
                .find(|s| s.part == part)
                .map_or(0, |s| s.bytes)
        };
        assert!((60_000..80_000).contains(&of(Part::Trash)));
        assert!((40_000..56_000).contains(&of(Part::Pictures)));
        assert!((20_000..40_000).contains(&of(Part::Cache)));
        assert!((8_000..40_000).contains(&of(Part::Programs)));
        // The second name of the picture takes no space.
        assert!((12_000..24_000).contains(&of(Part::Other)));
        assert_eq!(shares[0].part, Part::Trash);
        on.store(false, Ordering::Relaxed);
        assert_eq!(home(&base, &dirs, &on), None);
    }
}

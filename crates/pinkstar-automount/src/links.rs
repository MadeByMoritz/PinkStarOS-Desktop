// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `/usb1`, `/usb2` ...: short names in the root directory for mounted USB
//! drives. Only links are made and removed, and only ones that point to
//! where UDisks2 mounts; a folder or file somebody called `/usb1` keeps its
//! name and its number is skipped.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use pinkstar_files::drives::Volume;

/// Where UDisks2 mounts for users.
const MOUNTS: [&str; 2] = ["/media/", "/run/media/"];

/// More numbers than anybody has sockets.
const MAX: u32 = 99;

/// The links in one directory (`/`, another one in tests).
#[derive(Debug)]
pub struct Links {
    dir: PathBuf,
    /// Number and target by volume.
    held: BTreeMap<String, (u32, PathBuf)>,
}

fn is_ours(link: &Path) -> bool {
    std::fs::read_link(link).is_ok_and(|to| {
        let to = to.to_string_lossy();
        MOUNTS.iter().any(|m| to.starts_with(m))
    })
}

impl Links {
    /// Starts empty; links left over from an earlier run are removed.
    pub fn new(dir: &Path) -> Self {
        for n in 1..=MAX {
            let link = dir.join(format!("usb{n}"));
            if is_ours(&link) {
                if let Err(e) = std::fs::remove_file(&link) {
                    tracing::warn!(error = %e, link = %link.display(), "old link stays");
                }
            }
        }
        Self {
            dir: dir.to_owned(),
            held: BTreeMap::new(),
        }
    }

    fn path(&self, n: u32) -> PathBuf {
        self.dir.join(format!("usb{n}"))
    }

    /// Bring the links in line with the volumes. A drive keeps its number
    /// while it is mounted; a new one gets the lowest that is free.
    pub fn update(&mut self, volumes: &[Volume]) -> io::Result<()> {
        let wanted: BTreeMap<&str, &PathBuf> = volumes
            .iter()
            .filter(|v| v.usb && !v.system)
            .filter_map(|v| Some((v.object_path.as_str(), v.mount_points.first()?)))
            .filter(|(_, to)| {
                let to = to.to_string_lossy();
                MOUNTS.iter().any(|m| to.starts_with(m))
            })
            .collect();
        let gone: Vec<String> = self
            .held
            .iter()
            .filter(|(id, (_, to))| wanted.get(id.as_str()).is_none_or(|w| *w != to))
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            if let Some((n, _)) = self.held.remove(&id) {
                let link = self.path(n);
                if is_ours(&link) {
                    std::fs::remove_file(link)?;
                }
            }
        }
        for (id, to) in wanted {
            if self.held.contains_key(id) {
                continue;
            }
            let free = (1..=MAX).find(|n| std::fs::symlink_metadata(self.path(*n)).is_err());
            let Some(n) = free else {
                tracing::warn!("no free name for {}", to.display());
                continue;
            };
            std::os::unix::fs::symlink(to, self.path(n))?;
            tracing::info!(link = %self.path(n).display(), to = %to.display(), "linked");
            self.held.insert(id.to_owned(), (n, to.clone()));
        }
        Ok(())
    }
}

/// The link to a mounted folder, for telling the user.
pub fn link_to(dir: &Path, mounted: &Path) -> Option<PathBuf> {
    (1..=MAX)
        .map(|n| dir.join(format!("usb{n}")))
        .find(|l| std::fs::read_link(l).is_ok_and(|to| to == mounted))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::plug::volume;

    fn stick(id: &str, at: &str) -> Volume {
        let mut v = volume(id);
        v.mount_points = vec![at.into()];
        v
    }

    fn to(dir: &Path, n: u32) -> Option<PathBuf> {
        std::fs::read_link(dir.join(format!("usb{n}"))).ok()
    }

    #[test]
    fn numbers_stay_with_their_drive_and_are_used_again() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut l = Links::new(dir);
        let (a, b) = (stick("/a", "/media/u/A"), stick("/b", "/media/u/B"));
        l.update(&[a.clone(), b.clone()]).unwrap();
        assert_eq!(to(dir, 1), Some("/media/u/A".into()));
        assert_eq!(to(dir, 2), Some("/media/u/B".into()));
        assert_eq!(
            link_to(dir, Path::new("/media/u/B")),
            Some(dir.join("usb2"))
        );
        l.update(std::slice::from_ref(&b)).unwrap();
        assert_eq!(to(dir, 1), None);
        assert_eq!(to(dir, 2), Some("/media/u/B".into()));
        l.update(&[b, stick("/c", "/media/u/C")]).unwrap();
        assert_eq!(to(dir, 1), Some("/media/u/C".into()));
    }

    #[test]
    fn foreign_names_and_mounts_are_not_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir(dir.join("usb1")).unwrap();
        std::os::unix::fs::symlink("/srv/data", dir.join("usb2")).unwrap();
        std::os::unix::fs::symlink("/media/u/old", dir.join("usb3")).unwrap();
        let mut l = Links::new(dir);
        assert_eq!(to(dir, 3), None, "left over from a crash");
        let mut inner = stick("/inner", "/media/u/D");
        inner.usb = false;
        l.update(&[stick("/a", "/media/u/A"), stick("/m", "/mnt/x"), inner])
            .unwrap();
        assert!(dir.join("usb1").is_dir());
        assert_eq!(to(dir, 2), Some("/srv/data".into()));
        assert_eq!(to(dir, 3), Some("/media/u/A".into()));
        assert_eq!(to(dir, 4), None);
        l.update(&[]).unwrap();
        assert_eq!(to(dir, 3), None);
        assert!(dir.join("usb1").is_dir());
    }
}

// SPDX-License-Identifier: LicenseRef-MOL-1.0
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::*;

fn write(p: &Path, data: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

/// Give up every capability of this thread, so that file modes count. Root
/// has them, and so does a user after a switch from root that kept them.
fn obey_permissions() {
    use rustix::thread::{set_capabilities, CapabilitySet, CapabilitySets};
    let none = CapabilitySet::empty();
    set_capabilities(
        None,
        CapabilitySets {
            effective: none,
            permitted: none,
            inheritable: none,
        },
    )
    .unwrap();
}

fn tree(root: &Path) {
    write(&root.join("src/a.txt"), b"alpha");
    write(&root.join("src/sub/b.bin"), &vec![7u8; 100_000]);
    fs::set_permissions(
        root.join("src/sub/b.bin"),
        fs::Permissions::from_mode(0o751),
    )
    .unwrap();
    std::os::unix::fs::symlink("../a.txt", root.join("src/sub/link")).unwrap();
    std::os::unix::fs::symlink("/nonexistent/target", root.join("src/broken")).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(root.join("src/a.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
}

fn no_temp_files(dir: &Path) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.contains(".orbit-") && name.ends_with(".part") {
                return false;
            }
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            }
        }
    }
    true
}

#[derive(Default)]
struct Recorder {
    conflicts: Vec<Conflict>,
    answers: Vec<ConflictAnswer>,
    errors: usize,
    error_answer: Option<ErrorAnswer>,
    last: Option<Progress>,
}

impl JobHandler for Recorder {
    fn progress(&mut self, p: &Progress) {
        self.last = Some(p.clone());
    }
    fn conflict(&mut self, c: &Conflict) -> ConflictAnswer {
        self.conflicts.push(c.clone());
        if self.answers.is_empty() {
            ConflictAnswer {
                resolution: Resolution::Skip,
                apply_to_all: false,
            }
        } else {
            self.answers.remove(0)
        }
    }
    fn error(&mut self, _e: &JobError) -> ErrorAnswer {
        self.errors += 1;
        self.error_answer.unwrap_or(ErrorAnswer::Skip)
    }
}

#[test]
fn copy_tree_preserves_metadata_and_links() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    tree(r);
    fs::create_dir(r.join("dst")).unwrap();
    let mut h = Recorder::default();
    let rep = copy(
        &[r.join("src")],
        &r.join("dst"),
        &CancelToken::new(),
        &mut h,
    );
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert!(!rep.cancelled);
    assert_eq!(rep.created, vec![r.join("dst/src")]);
    let d = r.join("dst/src");
    assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(fs::read(d.join("sub/b.bin")).unwrap().len(), 100_000);
    assert_eq!(
        fs::metadata(d.join("sub/b.bin")).unwrap().mode() & 0o777,
        0o751
    );
    assert_eq!(
        fs::metadata(d.join("a.txt")).unwrap().mtime(),
        fs::metadata(r.join("src/a.txt")).unwrap().mtime()
    );
    assert_eq!(
        fs::read_link(d.join("sub/link")).unwrap(),
        Path::new("../a.txt")
    );
    assert_eq!(
        fs::read_link(d.join("broken")).unwrap(),
        Path::new("/nonexistent/target")
    );
    let last = h.last.unwrap();
    assert_eq!(last.phase, Phase::Finished);
    assert_eq!(last.done_files, last.total_files);
    assert_eq!(last.done_bytes, last.total_bytes);
    assert_eq!(last.total_bytes, 100_005);
    assert!(no_temp_files(r));
}

#[test]
fn conflicts_skip_overwrite_keep_both_and_remember() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    write(&r.join("a/x.txt"), b"new x");
    write(&r.join("a/y.txt"), b"new y");
    write(&r.join("a/z.txt"), b"new z");
    write(&r.join("dst/a/x.txt"), b"old x");
    write(&r.join("dst/a/y.txt"), b"old y");
    write(&r.join("dst/a/z.txt"), b"old z");
    write(&r.join("dst/a/keep.txt"), b"untouched");
    let mut h = Recorder {
        answers: vec![
            // Folder onto folder: merge.
            ConflictAnswer {
                resolution: Resolution::Overwrite,
                apply_to_all: false,
            },
            ConflictAnswer {
                resolution: Resolution::Overwrite,
                apply_to_all: false,
            },
            ConflictAnswer {
                resolution: Resolution::KeepBoth,
                apply_to_all: false,
            },
            ConflictAnswer {
                resolution: Resolution::Skip,
                apply_to_all: false,
            },
        ],
        ..Recorder::default()
    };
    let mut names: Vec<PathBuf> = fs::read_dir(r.join("a"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    names.sort();
    let rep = copy(&[r.join("a")], &r.join("dst"), &CancelToken::new(), &mut h);
    assert_eq!(h.conflicts.len(), 4);
    assert!(h.conflicts[0].source_is_dir && h.conflicts[0].target_is_dir);
    assert_eq!(rep.skipped.len(), 1);
    assert_eq!(fs::read(r.join("dst/a/keep.txt")).unwrap(), b"untouched");
    // The order of entries in a folder is not defined; check by content.
    let contents: Vec<Vec<u8>> = ["x.txt", "y.txt", "z.txt"]
        .iter()
        .map(|n| fs::read(r.join("dst/a").join(n)).unwrap())
        .collect();
    assert_eq!(contents.iter().filter(|c| c.starts_with(b"new")).count(), 1);
    assert_eq!(contents.iter().filter(|c| c.starts_with(b"old")).count(), 2);
    let both: Vec<_> = fs::read_dir(r.join("dst/a"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(" (2)"))
        .collect();
    assert_eq!(both.len(), 1);

    // "Apply to all" asks only once.
    let mut h = Recorder {
        answers: vec![ConflictAnswer {
            resolution: Resolution::Overwrite,
            apply_to_all: true,
        }],
        ..Recorder::default()
    };
    copy(&[r.join("a")], &r.join("dst"), &CancelToken::new(), &mut h);
    assert_eq!(h.conflicts.len(), 1);
    for n in ["x.txt", "y.txt", "z.txt"] {
        assert!(fs::read(r.join("dst/a").join(n))
            .unwrap()
            .starts_with(b"new"));
    }

    // Cancel as an answer stops the job.
    let mut h = Recorder {
        answers: vec![ConflictAnswer {
            resolution: Resolution::Cancel,
            apply_to_all: false,
        }],
        ..Recorder::default()
    };
    let rep = copy(&[r.join("a")], &r.join("dst"), &CancelToken::new(), &mut h);
    assert!(rep.cancelled);
}

#[test]
fn type_mismatch_overwrite_and_copy_onto_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    write(&r.join("src/thing"), b"file now");
    write(&r.join("dst/thing/inner"), b"was a folder");
    let rep = copy(
        &[r.join("src/thing")],
        &r.join("dst"),
        &CancelToken::new(),
        &mut FixedHandler(Resolution::Overwrite),
    );
    assert!(rep.errors.is_empty());
    assert_eq!(fs::read(r.join("dst/thing")).unwrap(), b"file now");

    // Copy into the same folder keeps both without asking.
    let mut h = Recorder::default();
    let rep = copy(
        &[r.join("src/thing")],
        &r.join("src"),
        &CancelToken::new(),
        &mut h,
    );
    assert!(h.conflicts.is_empty());
    assert_eq!(rep.created, vec![r.join("src/thing (2)")]);

    // A folder cannot be copied into itself.
    let mut h = Recorder::default();
    let rep = copy(
        &[r.join("src")],
        &r.join("src"),
        &CancelToken::new(),
        &mut h,
    );
    assert_eq!(h.errors, 1);
    assert_eq!(rep.errors.len(), 1);
}

struct CancelAfter {
    token: CancelToken,
    after_bytes: u64,
}

impl JobHandler for CancelAfter {
    fn progress(&mut self, p: &Progress) {
        if p.phase == Phase::Working && p.done_bytes >= self.after_bytes {
            self.token.cancel();
        }
    }
}

#[test]
fn cancel_mid_copy_leaves_no_partial_file() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    let size = 48 << 20;
    let mut data = vec![0u8; size];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i % 251) as u8;
    }
    write(&r.join("big.bin"), &data);
    write(&r.join("dst/big.bin"), b"previous version");
    let token = CancelToken::new();
    let mut h = CancelAfter {
        token: token.clone(),
        after_bytes: 1,
    };
    struct Over<'a>(&'a mut CancelAfter);
    impl JobHandler for Over<'_> {
        fn progress(&mut self, p: &Progress) {
            self.0.progress(p);
        }
        fn conflict(&mut self, _c: &Conflict) -> ConflictAnswer {
            ConflictAnswer {
                resolution: Resolution::Overwrite,
                apply_to_all: true,
            }
        }
    }
    let rep = copy(
        &[r.join("big.bin")],
        &r.join("dst"),
        &token,
        &mut Over(&mut h),
    );
    let result = fs::read(r.join("dst/big.bin")).unwrap();
    // Either the old file is untouched (cancelled mid-copy) or, on a file
    // system with reflinks where the copy is a single step, the new one is
    // complete. Never anything in between.
    assert!(result == b"previous version" || result == data);
    if result == b"previous version" {
        assert!(rep.cancelled);
    }
    assert!(no_temp_files(r));
}

#[test]
fn errors_are_reported_and_job_continues() {
    obey_permissions();
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    write(&r.join("src/ok1"), b"1");
    write(&r.join("src/secret"), b"s");
    write(&r.join("src/ok2"), b"2");
    fs::set_permissions(r.join("src/secret"), fs::Permissions::from_mode(0o000)).unwrap();
    fs::create_dir(r.join("dst")).unwrap();
    let mut h = Recorder::default();
    let rep = copy(
        &[r.join("src")],
        &r.join("dst"),
        &CancelToken::new(),
        &mut h,
    );
    assert_eq!(h.errors, 1);
    assert_eq!(rep.errors.len(), 1);
    assert_eq!(rep.errors[0].path, r.join("src/secret"));
    assert!(r.join("dst/src/ok1").exists() && r.join("dst/src/ok2").exists());
    assert!(!r.join("dst/src/secret").exists());
    let last = h.last.unwrap();
    assert_eq!(
        last.done_files, last.total_files,
        "skipped files still count"
    );
    assert!(no_temp_files(r));

    // Abort stops at the first error.
    let mut h = Recorder {
        error_answer: Some(ErrorAnswer::Abort),
        ..Recorder::default()
    };
    fs::remove_dir_all(r.join("dst/src")).unwrap();
    let rep = copy(
        &[r.join("src")],
        &r.join("dst"),
        &CancelToken::new(),
        &mut h,
    );
    assert!(rep.cancelled);
    fs::set_permissions(r.join("src/secret"), fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn move_same_fs_and_merge() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    tree(r);
    write(&r.join("dst/src/a.txt"), b"older");
    write(&r.join("dst/src/extra"), b"stays");
    let ino = fs::metadata(r.join("src/sub/b.bin")).unwrap().ino();
    let rep = move_to(
        &[r.join("src")],
        &r.join("dst"),
        &CancelToken::new(),
        &mut FixedHandler(Resolution::Overwrite),
    );
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert!(!r.join("src").exists(), "emptied source folder is removed");
    assert_eq!(fs::read(r.join("dst/src/a.txt")).unwrap(), b"alpha");
    assert_eq!(fs::read(r.join("dst/src/extra")).unwrap(), b"stays");
    assert_eq!(
        fs::metadata(r.join("dst/src/sub/b.bin")).unwrap().ino(),
        ino,
        "renamed, not copied"
    );
    // Moving to where it already is does nothing.
    let rep = move_to(
        &[r.join("dst/src")],
        &r.join("dst"),
        &CancelToken::new(),
        &mut Recorder::default(),
    );
    assert!(rep.errors.is_empty() && r.join("dst/src").exists());
}

#[test]
fn move_across_file_systems() {
    let shm = Path::new("/dev/shm");
    let tmp = tempfile::tempdir().unwrap();
    let Ok(other) = tempfile::tempdir_in(shm) else {
        return;
    };
    let dev = |p: &Path| fs::metadata(p).unwrap().dev();
    if dev(tmp.path()) == dev(other.path()) {
        return;
    }
    tree(tmp.path());
    let rep = move_to(
        &[tmp.path().join("src")],
        other.path(),
        &CancelToken::new(),
        &mut Recorder::default(),
    );
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert!(!tmp.path().join("src").exists());
    let d = other.path().join("src");
    assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(
        fs::read_link(d.join("sub/link")).unwrap(),
        Path::new("../a.txt")
    );
    assert_eq!(rep.done_bytes, 100_005);
}

#[test]
fn delete_recursive_including_read_only_dirs() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    tree(r);
    fs::set_permissions(r.join("src/sub"), fs::Permissions::from_mode(0o555)).unwrap();
    // The link target outside must survive: links are not followed.
    write(&r.join("outside/keep"), b"k");
    std::os::unix::fs::symlink(r.join("outside"), r.join("src/out-link")).unwrap();
    let mut h = Recorder::default();
    let rep = delete(&[r.join("src")], &CancelToken::new(), &mut h);
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert!(!r.join("src").exists());
    assert!(r.join("outside/keep").exists());
    assert_eq!(h.last.unwrap().done_files, 7);
}

#[test]
fn cancel_before_start() {
    let tmp = tempfile::tempdir().unwrap();
    tree(tmp.path());
    let t = CancelToken::new();
    t.cancel();
    let rep = delete(&[tmp.path().join("src")], &t, &mut Recorder::default());
    assert!(rep.cancelled);
    assert!(tmp.path().join("src/a.txt").exists());
}

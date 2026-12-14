// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `theme`: merges icons and cursors into one installable theme directory.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use crate::{cursors, icons, Context, Error, Result};

pub fn build(root: &Path, with_preview: bool) -> Result<()> {
    let cursor_dir = cursors::build(root, with_preview)?;
    let icon_dir = icons::build(root, with_preview)?;
    let name = icon_dir
        .file_name()
        .ok_or_else(|| Error::new("icon theme has no name"))?;
    let out = root.join("dist/theme").join(name);
    if out.exists() {
        fs::remove_dir_all(&out).context(|| format!("cannot remove {}", out.display()))?;
    }
    copy_tree(&icon_dir, &out)?;
    // An icon theme directory with a cursors/ subdirectory is also a cursor
    // theme; index.theme serves both.
    copy_tree(&cursor_dir.join("cursors"), &out.join("cursors"))?;
    let index = out.join("index.theme");
    let text = fs::read_to_string(&index).context(|| format!("cannot read {}", index.display()))?;
    let text: String = text
        .lines()
        .map(|line| match line.strip_prefix("Comment=") {
            Some(comment) => format!("Comment={comment}, with cursors\n"),
            None => format!("{line}\n"),
        })
        .collect();
    fs::write(&index, text).context(|| format!("cannot write {}", index.display()))?;
    println!("wrote {}", out.display());
    Ok(())
}

/// Copies a directory tree, recreating symlinks instead of following them.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).context(|| format!("cannot create {}", to.display()))?;
    for entry in fs::read_dir(from).context(|| format!("cannot read {}", from.display()))? {
        let entry = entry.context(|| format!("cannot read {}", from.display()))?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        let kind = entry
            .file_type()
            .context(|| format!("cannot stat {}", source.display()))?;
        if kind.is_symlink() {
            let link = fs::read_link(&source)
                .context(|| format!("cannot read link {}", source.display()))?;
            symlink(&link, &target).context(|| format!("cannot create {}", target.display()))?;
        } else if kind.is_dir() {
            copy_tree(&source, &target)?;
        } else {
            fs::copy(&source, &target).context(|| format!("cannot copy {}", source.display()))?;
        }
    }
    Ok(())
}

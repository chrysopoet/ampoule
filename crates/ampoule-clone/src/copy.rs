//! Copying a folder and applying a changeset, file by file.

use std::fs;
use std::io;
use std::path::Path;

use ampoule_sandbox::Changeset;

use crate::{sys, Strategy};

/// Copies the folder `from` to `to`, which must not exist. Files, links and folders are copied;
/// anything else is left out, as the snapshot leaves it out.
pub(crate) fn copy_tree(from: &Path, to: &Path, strategy: Strategy) -> io::Result<()> {
    if strategy == Strategy::Clone && sys::clone_tree(from, to).is_ok() {
        return Ok(());
    }
    // A failed clone may have left part of the tree.
    if to.exists() {
        fs::remove_dir_all(to)?;
    }
    copy_dir(from, to, strategy == Strategy::Clone)
}

fn copy_dir(from: &Path, to: &Path, native: bool) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&source, &target, native)?;
        } else if kind.is_symlink() || kind.is_file() {
            copy_entry(&source, &target, native)?;
        }
    }
    fs::set_permissions(to, fs::metadata(from)?.permissions())
}

/// Copies one file or link to `to`, which must not exist.
fn copy_entry(from: &Path, to: &Path, native: bool) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_symlink() {
        return sys::symlink(&fs::read_link(from)?, to);
    }
    if native && sys::clone_file(from, to).is_ok() {
        return fs::set_permissions(to, fs::metadata(from)?.permissions());
    }
    fs::copy(from, to).map(|_| ())
}

/// Makes `source` equal the changes the copy at `root` holds. Each file is written beside its place
/// and renamed into it, so a path is never half written.
pub(crate) fn apply(changes: &Changeset, root: &Path, source: &Path) -> io::Result<()> {
    for path in changes.added.iter().chain(&changes.changed) {
        let (from, to) = (root.join(path), source.join(path));
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut name = std::ffi::OsString::from(".");
        name.push(to.file_name().unwrap_or_default());
        name.push(".ampoule-tmp");
        let beside = to.with_file_name(name);
        let _ = fs::remove_file(&beside);
        copy_entry(&from, &beside, false)?;
        fs::rename(&beside, &to)?;
    }
    for path in &changes.deleted {
        fs::remove_file(source.join(path))?;
    }
    Ok(())
}

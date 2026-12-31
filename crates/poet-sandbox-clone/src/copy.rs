//! Copying a folder and applying a changeset, file by file.

use std::fs;
use std::io;
use std::path::Path;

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

/// Copies one file or link to `to`, which must not exist; `native` clones where the system can.
pub(crate) fn copy_entry(from: &Path, to: &Path, native: bool) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_symlink() {
        return sys::symlink(&fs::read_link(from)?, to);
    }
    if native && sys::clone_file(from, to).is_ok() {
        return fs::set_permissions(to, fs::metadata(from)?.permissions());
    }
    sys::copy_shared(from, to).map(|_| ())
}

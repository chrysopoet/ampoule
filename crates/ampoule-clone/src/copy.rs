//! Copying a folder and applying a changeset, file by file.

use std::fs;
use std::io;
use std::path::Path;

use ampoule_sandbox::{Change, Changeset, Kind};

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

/// Makes `source` equal the changes the copy at `root` holds (ADR 0052). Deleted entries go
/// first, deepest first, a directory only with `rmdir`; then a directory that became a file or a
/// link; then added directories, parents first, with the copy's permissions; then files and links,
/// each written beside its place and renamed into it, so a path is never half written. What it may
/// remove was checked before by `Changeset::check_applicable`.
pub(crate) fn apply(changes: &Changeset, root: &Path, source: &Path) -> io::Result<()> {
    let depth = |change: &&Change| change.path.components().count();
    let mut deleted: Vec<&Change> = changes.deleted.iter().collect();
    deleted.sort_by_key(|change| std::cmp::Reverse(depth(change)));
    for change in deleted {
        remove(&source.join(&change.path))?;
    }
    let written: Vec<&Change> = changes.added.iter().chain(&changes.changed).collect();
    let mut no_longer_directories: Vec<&&Change> = written
        .iter()
        .filter(|change| change.kind != Kind::Directory)
        .filter(|change| is_directory(&source.join(&change.path)))
        .collect();
    no_longer_directories.sort_by_key(|change| std::cmp::Reverse(depth(change)));
    for change in no_longer_directories {
        fs::remove_dir(source.join(&change.path))?;
    }
    let mut directories: Vec<&&Change> = written
        .iter()
        .filter(|change| change.kind == Kind::Directory)
        .collect();
    directories.sort_by_key(|change| depth(change));
    for change in directories {
        let to = source.join(&change.path);
        if !is_directory(&to) {
            if fs::symlink_metadata(&to).is_ok() {
                fs::remove_file(&to)?;
            }
            fs::create_dir_all(&to)?;
        }
        fs::set_permissions(&to, fs::metadata(root.join(&change.path))?.permissions())?;
    }
    for change in written
        .iter()
        .filter(|change| change.kind != Kind::Directory)
    {
        let (from, to) = (root.join(&change.path), source.join(&change.path));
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
    Ok(())
}

/// Whether `path` is a directory, not following a link.
fn is_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// Removes the entry at `path`: a directory with `rmdir`, so one that is not empty is an error and
/// never removed with what it holds.
fn remove(path: &Path) -> io::Result<()> {
    if is_directory(path) {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

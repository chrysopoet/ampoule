//! Writing changes from one folder into another (ADR 0052, ADR 0053). An apply stages every file
//! beside its place, then commits; a commit can be run again after a crash and finishes what the
//! first one began. A mirror makes paths of one folder what they are in another, for a revert and a
//! refresh.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Change, Changeset, Kind};

use crate::copy::copy_entry;

/// Where a file bound for `to`'s path `path` is staged: beside its place, under a hidden name.
pub(crate) fn beside(to: &Path, path: &Path) -> PathBuf {
    let target = to.join(path);
    let mut name = std::ffi::OsString::from(".");
    name.push(target.file_name().unwrap_or_default());
    name.push(".ampoule-tmp");
    target.with_file_name(name)
}

fn depth(change: &&Change) -> usize {
    change.path.components().count()
}

fn is_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// The files and links of `changes` that are written, added or changed.
fn written(changes: &Changeset) -> impl Iterator<Item = &Change> {
    changes
        .added
        .iter()
        .chain(&changes.changed)
        .filter(|change| change.kind != Kind::Directory)
}

/// Copies each file and link that `changes` writes from `from` to beside its place in `to`, making
/// the folders they go in. Nothing in `to` is replaced yet.
pub(crate) fn stage(changes: &Changeset, from: &Path, to: &Path) -> io::Result<()> {
    for change in written(changes) {
        let staged = beside(to, &change.path);
        if let Some(parent) = staged.parent() {
            fs::create_dir_all(parent)?;
        }
        if exists(&staged) {
            fs::remove_file(&staged)?;
        }
        copy_entry(&from.join(&change.path), &staged, false)?;
    }
    Ok(())
}

/// Removes what [`stage`] wrote, after an apply that is not going on.
pub(crate) fn unstage(changes: &Changeset, to: &Path) {
    for change in written(changes) {
        let _ = fs::remove_file(beside(to, &change.path));
    }
}

/// Makes `to` hold the staged `changes`: deleted entries go first, deepest first, a directory only
/// with `rmdir`; then a directory that becomes a file or a link; then added directories, parents
/// first, with `from`'s permissions; then each staged file is renamed into its place. Each step
/// skips what is already done, so a commit interrupted by a crash is finished by running it again.
pub(crate) fn commit(changes: &Changeset, from: &Path, to: &Path) -> io::Result<()> {
    let mut deleted: Vec<&Change> = changes.deleted.iter().collect();
    deleted.sort_by_key(|change| std::cmp::Reverse(depth(change)));
    for change in deleted {
        let target = to.join(&change.path);
        if is_directory(&target) {
            fs::remove_dir(&target)?;
        } else if exists(&target) {
            fs::remove_file(&target)?;
        }
    }
    let mut no_longer_directories: Vec<&Change> = written(changes)
        .filter(|change| is_directory(&to.join(&change.path)))
        .collect();
    no_longer_directories.sort_by_key(|change| std::cmp::Reverse(depth(change)));
    for change in no_longer_directories {
        fs::remove_dir(to.join(&change.path))?;
    }
    let mut directories: Vec<&Change> = changes
        .added
        .iter()
        .chain(&changes.changed)
        .filter(|change| change.kind == Kind::Directory)
        .collect();
    directories.sort_by_key(depth);
    for change in directories {
        let target = to.join(&change.path);
        if !is_directory(&target) {
            if exists(&target) {
                fs::remove_file(&target)?;
            }
            fs::create_dir_all(&target)?;
        }
        if let Ok(meta) = fs::metadata(from.join(&change.path)) {
            fs::set_permissions(&target, meta.permissions())?;
        }
    }
    for change in written(changes) {
        let staged = beside(to, &change.path);
        if exists(&staged) {
            fs::rename(&staged, to.join(&change.path))?;
        }
    }
    Ok(())
}

/// Makes each of `paths` in `to` what it is in `from` now: a file or a link copied, a directory
/// made, nothing removed. Removals go deepest first, a directory only with `rmdir`; directories are
/// made parents first; files and links last.
///
/// `to` is a copy a guest may have open through virtio-fs (ADR 0053). A file that is there already
/// is written in place, keeping its inode: a guest that looked at it before sees a file replaced by
/// a rename as missing for some seconds, until its cache of the entry runs out (measured with
/// libkrun 1.19.8), while it sees an in-place write, a new file and a removal at once. A file that
/// is not there is made where it goes, and a link is made after the entry is removed.
pub(crate) fn mirror(paths: &[PathBuf], from: &Path, to: &Path) -> io::Result<()> {
    let wanted: Vec<(&PathBuf, Option<Kind>)> = paths
        .iter()
        .map(|path| (path, kind_at(&from.join(path))))
        .collect();
    let mut removals: Vec<&(&PathBuf, Option<Kind>)> = wanted
        .iter()
        .filter(|(path, kind)| {
            let target = to.join(path);
            match kind {
                Some(Kind::Directory) => exists(&target) && !is_directory(&target),
                Some(_) => is_directory(&target),
                None => exists(&target),
            }
        })
        .collect();
    removals.sort_by_key(|(path, _)| std::cmp::Reverse(path.components().count()));
    for (path, _) in removals {
        let target = to.join(path);
        if is_directory(&target) {
            fs::remove_dir(&target)?;
        } else {
            fs::remove_file(&target)?;
        }
    }
    let mut directories: Vec<&PathBuf> = wanted
        .iter()
        .filter(|(_, kind)| *kind == Some(Kind::Directory))
        .map(|(path, _)| *path)
        .collect();
    directories.sort_by_key(|path| path.components().count());
    for path in directories {
        let target = to.join(path);
        fs::create_dir_all(&target)?;
        fs::set_permissions(&target, fs::metadata(from.join(path))?.permissions())?;
    }
    for (path, kind) in &wanted {
        let (source, target) = (from.join(path), to.join(path));
        match kind {
            Some(Kind::File) => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                if fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_symlink()) {
                    fs::remove_file(&target)?;
                }
                write_in_place(&source, &target)?;
            }
            Some(Kind::Symlink) => {
                if exists(&target) {
                    fs::remove_file(&target)?;
                }
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                copy_entry(&source, &target, false)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Writes the content and permissions of the file `from` into `to`: into the same file when it is
/// there, so it keeps its inode, or a new one.
fn write_in_place(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = fs::File::open(from)?;
    let mut target = fs::File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(to)?;
    io::copy(&mut source, &mut target)?;
    target.set_permissions(source.metadata()?.permissions())
}

/// What is at `path`, not following a link.
fn kind_at(path: &Path) -> Option<Kind> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.is_symlink() {
        Some(Kind::Symlink)
    } else if meta.is_file() {
        Some(Kind::File)
    } else if meta.is_dir() {
        Some(Kind::Directory)
    } else {
        None
    }
}

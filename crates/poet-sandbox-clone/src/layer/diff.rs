//! Upper-directory scanning, changeset diffing, conflict detection, and apply/discard writes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use poet_sandbox::{Change, Changeset, Entry, Kind, Pending, Stamp};
use poet_sandbox_upper::{classify, guest_permissions, host_permissions, Upper};

use crate::{sys, write};

use super::state::{set_permissions, stamp};

fn kind_of(meta: &fs::Metadata) -> Option<Kind> {
    if meta.is_symlink() {
        Some(Kind::Symlink)
    } else if meta.is_dir() {
        Some(Kind::Directory)
    } else if meta.is_file() {
        Some(Kind::File)
    } else {
        None
    }
}

/// What the caller's folder has at `path`; nothing also when a folder on its way is a file there,
/// as when the layer made a folder where the caller has a file.
pub(super) fn lstat(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Every entry of the upper folder, by path relative to it, parents before children.
pub(super) fn walk_upper(upper: &Path) -> io::Result<Vec<(PathBuf, Upper, fs::Metadata)>> {
    let mut found = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let mut names: Vec<_> = match fs::read_dir(upper.join(&folder)) {
            Ok(entries) => entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<_>>()?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        names.sort();
        for name in names {
            let path = folder.join(name);
            if let Some((kind, meta)) = classify(&upper.join(&path))? {
                if matches!(kind, Upper::Directory { .. }) {
                    folders.push(path.clone());
                }
                found.push((path, kind, meta));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

/// Every entry under `dir` of the caller's folder, with its kind, by path relative to `root`.
pub(super) fn below(root: &Path, dir: &Path) -> io::Result<Vec<(PathBuf, Kind)>> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(root.join(&folder))? {
            let entry = entry?;
            let path = folder.join(entry.file_name());
            let Some(kind) = kind_of(&fs::symlink_metadata(entry.path())?) else {
                continue;
            };
            if kind == Kind::Directory {
                folders.push(path.clone());
            }
            found.push((path, kind));
        }
    }
    Ok(found)
}

/// Whether two regular files hold the same bytes.
fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (crate::sys::open_shared(a)?, crate::sys::open_shared(b)?);
    let (mut x, mut y) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let n = read_full(&mut a, &mut x)?;
        let m = read_full(&mut b, &mut y)?;
        if n != m || x[..n] != y[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

fn read_full(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// Whether the upper folder's `path` differs from the caller's: a file copied up and left as it
/// was, by an editor that opened it for writing, say, is not a change.
fn differs(
    upper: &Path,
    source: &Path,
    path: &Path,
    kind: Upper,
    meta: &fs::Metadata,
    theirs: &fs::Metadata,
) -> io::Result<bool> {
    let (ours, theirs_path) = (upper.join(path), source.join(path));
    Ok(match kind {
        Upper::Symlink => {
            !theirs.is_symlink() || fs::read_link(&ours)? != fs::read_link(&theirs_path)?
        }
        Upper::File => {
            !theirs.is_file()
                || meta.len() != theirs.len()
                || guest_permissions(&ours, meta) != host_permissions(theirs)
                || !same_bytes(&ours, &theirs_path)?
        }
        Upper::Directory { .. } | Upper::Whiteout => false,
    })
}

/// The entries under the caller's folder `dir`, deleted with it by the layer: those the copy saw.
/// A file or a link the caller added or changed after `since`, when the layer first changed `dir`,
/// is the caller's and not a deletion of the copy. A folder is judged by its entries.
fn deleted_below(source: &Path, dir: &Path, since: Stamp) -> io::Result<Vec<(PathBuf, Kind)>> {
    let mut seen = Vec::new();
    for (path, kind) in below(source, dir)? {
        let newer = kind != Kind::Directory
            && lstat(&source.join(&path))?.is_some_and(|meta| stamp(&meta) > since);
        if !newer {
            seen.push((path, kind));
        }
    }
    Ok(seen)
}

/// The changes of the upper folder over the caller's folder. `reference` gives, for a path, the
/// time after which a change of the caller's folder there is not the copy's.
pub(super) fn changes(
    upper: &Path,
    source: &Path,
    reference: &dyn Fn(&Path) -> Stamp,
) -> io::Result<Pending> {
    let mut set = Changeset::default();
    let mut seen = BTreeMap::new();
    let entries = walk_upper(upper)?;
    let in_upper: BTreeSet<&Path> = entries.iter().map(|(path, ..)| path.as_path()).collect();
    for (path, kind, meta) in &entries {
        let theirs = lstat(&source.join(path))?;
        let entry = |kind: Kind| {
            Some(Entry {
                kind,
                changed: stamp(meta),
            })
        };
        match (kind, &theirs) {
            (Upper::Whiteout, None) => {}
            (Upper::Whiteout, Some(theirs)) => {
                let Some(their_kind) = kind_of(theirs) else {
                    continue;
                };
                set.deleted.push(Change::new(path, their_kind));
                seen.insert(path.clone(), None);
                if their_kind == Kind::Directory {
                    for (below, kind) in deleted_below(source, path, reference(path))? {
                        set.deleted.push(Change::new(&below, kind));
                        seen.insert(below, None);
                    }
                }
            }
            (Upper::Directory { .. }, None) => {
                set.added.push(Change::new(path, Kind::Directory));
                seen.insert(path.clone(), entry(Kind::Directory));
            }
            (Upper::Directory { opaque }, Some(theirs)) => {
                if !theirs.is_dir() {
                    set.changed.push(Change::new(path, Kind::Directory));
                    seen.insert(path.clone(), entry(Kind::Directory));
                } else if *opaque {
                    // The folder was deleted and made again: what the caller has in it and the
                    // layer does not is deleted.
                    for (below, kind) in deleted_below(source, path, reference(path))? {
                        if !in_upper.contains(below.as_path()) {
                            set.deleted.push(Change::new(&below, kind));
                            seen.insert(below, None);
                        }
                    }
                }
            }
            (Upper::File | Upper::Symlink, None) => {
                let kind = if *kind == Upper::File {
                    Kind::File
                } else {
                    Kind::Symlink
                };
                set.added.push(Change::new(path, kind));
                seen.insert(path.clone(), entry(kind));
            }
            (Upper::File | Upper::Symlink, Some(theirs)) => {
                if theirs.is_dir() {
                    // A folder of the caller's replaced by a file: what it held is deleted.
                    for (below, kind) in deleted_below(source, path, reference(path))? {
                        set.deleted.push(Change::new(&below, kind));
                        seen.insert(below, None);
                    }
                }
                if differs(upper, source, path, *kind, meta, theirs)? {
                    let kind = if *kind == Upper::File {
                        Kind::File
                    } else {
                        Kind::Symlink
                    };
                    set.changed.push(Change::new(path, kind));
                    seen.insert(path.clone(), entry(kind));
                }
            }
        }
    }
    for list in [&mut set.added, &mut set.changed, &mut set.deleted] {
        list.sort_by(|a, b| a.path.cmp(&b.path));
        list.dedup_by(|a, b| a.path == b.path);
    }
    Ok(Pending {
        changeset: set,
        seen,
    })
}

/// Whether the caller's folder changed `path` after `reference`. A folder's change time moves with
/// every entry added to it or removed, so a folder is judged by its entries, each on its own, and
/// never by its time.
pub(super) fn changed_after(source: &Path, path: &Path, reference: Stamp) -> io::Result<bool> {
    Ok(lstat(&source.join(path))?.is_some_and(|meta| !meta.is_dir() && stamp(&meta) > reference))
}

/// Stage data only. Do not copy overlay attributes onto the host. Create with
/// ordinary read/write bits, then restore executable bits and any bits the
/// umask removed through the open descriptor, before publishing the file.
#[cfg(unix)]
fn stage_file(ours: &Path, staged: &Path) -> io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut input = sys::open_shared(ours)?;
    let mode = guest_permissions(ours, &input.metadata()?);
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode & 0o666)
        .open(staged)?;
    io::copy(&mut input, &mut output)?;
    if host_permissions(&output.metadata()?) != mode {
        output.set_permissions(fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn stage_file(ours: &Path, staged: &Path) -> io::Result<()> {
    sys::copy_shared(ours, staged).map(|_| ())
}

/// Writes one change from the upper folder to the caller's folder: a file or a link beside its place
/// and renamed in, a folder made, a deleted path removed.
pub(super) fn write_one(
    upper: &Path,
    source: &Path,
    change: &Change,
    deleted: bool,
) -> io::Result<()> {
    let target = source.join(&change.path);
    if deleted {
        return match lstat(&target)? {
            Some(meta) if meta.is_dir() => fs::remove_dir_all(&target),
            Some(_) => fs::remove_file(&target),
            None => Ok(()),
        };
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let ours = upper.join(&change.path);
    match change.kind {
        Kind::Directory => {
            if let Some(meta) = lstat(&target)? {
                if !meta.is_dir() {
                    fs::remove_file(&target)?;
                }
            }
            fs::create_dir_all(&target)?;
            let meta = fs::symlink_metadata(&ours)?;
            set_permissions(&target, guest_permissions(&ours, &meta))
        }
        Kind::File => {
            let staged = write::beside(source, &change.path);
            let _ = fs::remove_file(&staged);
            stage_file(&ours, &staged)?;
            replace(&staged, &target)
        }
        Kind::Symlink => {
            let staged = write::beside(source, &change.path);
            let _ = fs::remove_file(&staged);
            sys::symlink(&fs::read_link(&ours)?, &staged)?;
            replace(&staged, &target)
        }
    }
}

/// Renames `staged` to `target`; a folder in the way is removed first.
fn replace(staged: &Path, target: &Path) -> io::Result<()> {
    if lstat(target)?.is_some_and(|meta| meta.is_dir()) {
        fs::remove_dir_all(target)?;
    }
    fs::rename(staged, target)
}

/// Removes `path` of the upper folder, whatever it is.
pub(super) fn remove_upper(upper: &Path, path: &Path) -> io::Result<()> {
    let target = upper.join(path);
    match lstat(&target)? {
        Some(meta) if meta.is_dir() => fs::remove_dir_all(target),
        Some(_) => fs::remove_file(target),
        None => Ok(()),
    }
}

/// Copies `path` of the caller's folder into the upper folder, for a path hidden by an opaque
/// folder, so a discard shows the caller's version again.
pub(super) fn copy_into_upper(upper: &Path, source: &Path, path: &Path) -> io::Result<()> {
    let (from, to) = (source.join(path), upper.join(path));
    let Some(meta) = lstat(&from)? else {
        return Ok(());
    };
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if meta.is_symlink() {
        sys::symlink(&fs::read_link(&from)?, &to)
    } else if meta.is_dir() {
        fs::create_dir_all(&to)?;
        for (below, _) in below(source, path)? {
            copy_into_upper(upper, source, &below)?;
        }
        Ok(())
    } else {
        sys::copy_shared(&from, &to).map(|_| ())
    }
}

pub(super) fn keep_paths(list: &[Change], paths: &[PathBuf]) -> Vec<Change> {
    list.iter()
        .filter(|change| paths.binary_search(&change.path).is_ok())
        .cloned()
        .collect()
}

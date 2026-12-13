//! Walks a tree with one thread per processor, sixteen at most (ADR k5mb, ADR 0027). The threads share
//! a queue of folders: each takes a folder, reads it, visits every entry, and puts its subfolders back
//! on the queue, so a deep tree and a wide one are both shared out. Used by the workspace's snapshots
//! and by the fingerprint of an image or a toolchain pack.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::thread;

/// What the workers share: the folders still to read, how many workers are reading one now, and the
/// first error.
struct Queue {
    state: Mutex<State>,
    wake: Condvar,
}

struct State {
    folders: Vec<(PathBuf, PathBuf)>,
    busy: usize,
    error: Option<io::Error>,
}

/// Calls `visit` with the path relative to `root` and the metadata (not followed) of every entry
/// under `root`, folders included, from several threads, in no set order. The first error stops the
/// walk and is returned.
pub fn walk(root: &Path, visit: &(dyn Fn(PathBuf, Metadata) + Sync)) -> io::Result<()> {
    let queue = Queue {
        state: Mutex::new(State {
            folders: vec![(root.to_path_buf(), PathBuf::new())],
            busy: 0,
            error: None,
        }),
        wake: Condvar::new(),
    };
    let workers = thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| work(&queue, visit));
        }
    });
    let state = queue.state.into_inner().unwrap_or_else(|p| p.into_inner());
    match state.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn work(queue: &Queue, visit: &(dyn Fn(PathBuf, Metadata) + Sync)) {
    loop {
        let (folder, relative) = {
            let mut state = queue.state.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if state.error.is_some() {
                    return;
                }
                if let Some(next) = state.folders.pop() {
                    state.busy += 1;
                    break next;
                }
                if state.busy == 0 {
                    queue.wake.notify_all();
                    return;
                }
                state = queue.wake.wait(state).unwrap_or_else(|p| p.into_inner());
            }
        };
        let read = read_folder(&folder, &relative, visit);
        let mut state = queue.state.lock().unwrap_or_else(|p| p.into_inner());
        state.busy -= 1;
        match read {
            Ok(subfolders) => state.folders.extend(subfolders),
            Err(error) => {
                state.error.get_or_insert(error);
            }
        }
        queue.wake.notify_all();
    }
}

/// Reads one folder: visits every entry, and returns its subfolders. A program may remove an entry
/// while the walk goes on: an entry gone between the read of its folder and its own, or a subfolder
/// gone before it is read, was not there, and is skipped. Only the walk's own root must be there.
fn read_folder(
    folder: &Path,
    relative: &Path,
    visit: &(dyn Fn(PathBuf, Metadata) + Sync),
) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    let gone = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let mut subfolders = Vec::new();
    let entries = match fs::read_dir(folder) {
        Err(error) if gone(&error) && !relative.as_os_str().is_empty() => return Ok(subfolders),
        other => other?,
    };
    for entry in entries {
        let entry = match entry {
            Err(error) if gone(&error) => continue,
            other => other?,
        };
        let path = entry.path();
        let name = relative.join(entry.file_name());
        let meta = match fs::symlink_metadata(&path) {
            Err(error) if gone(&error) => continue,
            other => other?,
        };
        if meta.is_dir() {
            subfolders.push((path.clone(), name.clone()));
        }
        visit(name, meta);
    }
    Ok(subfolders)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::walk;

    #[test]
    fn every_file_and_folder_of_a_deep_and_wide_tree_is_found_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut expected_files = BTreeSet::new();
        let mut expected_folders = BTreeSet::new();
        let mut deep = PathBuf::new();
        for level in 0..20 {
            deep.push(format!("d{level}"));
            expected_folders.insert(deep.clone());
            std::fs::create_dir_all(dir.path().join(&deep)).unwrap();
            let file = deep.join("f");
            std::fs::write(dir.path().join(&file), "").unwrap();
            expected_files.insert(file);
        }
        for wide in 0..300 {
            let folder = PathBuf::from(format!("w{wide}"));
            std::fs::create_dir(dir.path().join(&folder)).unwrap();
            expected_folders.insert(folder.clone());
            let file = folder.join("g");
            std::fs::write(dir.path().join(&file), "").unwrap();
            expected_files.insert(file);
        }
        let files = Mutex::new(Vec::new());
        let folders = Mutex::new(Vec::new());
        walk(dir.path(), &|path, meta| {
            if meta.is_dir() {
                folders.lock().unwrap().push(path)
            } else {
                files.lock().unwrap().push(path)
            }
        })
        .unwrap();
        let (files, folders) = (files.into_inner().unwrap(), folders.into_inner().unwrap());
        assert_eq!(
            files.len(),
            expected_files.len(),
            "a file was visited twice"
        );
        assert_eq!(files.into_iter().collect::<BTreeSet<_>>(), expected_files);
        assert_eq!(folders.len(), expected_folders.len());
        assert_eq!(
            folders.into_iter().collect::<BTreeSet<_>>(),
            expected_folders
        );
    }

    #[test]
    fn a_folder_that_is_not_there_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(walk(&dir.path().join("none"), &|_, _| {}).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_subfolder_that_cannot_be_read_stops_the_walk_with_its_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("a/locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("f"), "").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads every folder; anyone else is refused.
        let is_root = std::fs::read_dir(&locked).is_ok();
        let result = walk(dir.path(), &|_, _| {});
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        if is_root {
            return;
        }
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }
}

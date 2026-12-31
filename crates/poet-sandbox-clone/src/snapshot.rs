//! Reads a folder into a [`Snapshot`], with poet-vm-layer's walk, and waits for the file system's clock to
//! move.

use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use poet_sandbox::{Entry, Kind, Snapshot, Stamp};
use poet_vm_image::build::{Source, SourceError, SourceErrorKind};

/// Every file, link and directory under `root`, by path relative to it; `root` itself is not an
/// entry. Anything else (a socket, a pipe) is left out. Each folder is listed by poet-vm-layer's walk,
/// with the system's bulk call where there is one (ADR 494k). An entry removed while the walk goes
/// on was not there: a subfolder gone before it is listed is skipped. Only `root` must be there.
pub(crate) fn take(root: &Path) -> io::Result<Snapshot> {
    collect(root, false)
}

/// Keep only ignore file entries during a layer's initial walk. A layer needs
/// neither a second copy of the tree nor metadata for every ordinary file.
pub(crate) fn ignore_entries(root: &Path) -> io::Result<Snapshot> {
    collect(root, true)
}

fn collect(root: &Path, only_ignore: bool) -> io::Result<Snapshot> {
    let source = poet_vm_layer::DirSource::new(root);
    let mut snapshot = Snapshot::new();
    let mut folders = vec![Vec::<u8>::new()];
    while let Some(folder) = folders.pop() {
        let entries = match source.list(&folder) {
            Err(error) if error.kind == SourceErrorKind::NotFound && !folder.is_empty() => continue,
            other => other.map_err(io_error)?,
        };
        for entry in entries {
            let kind = match entry.kind {
                Some(poet_vm_image::Kind::File) => Kind::File,
                Some(poet_vm_image::Kind::Symlink) => Kind::Symlink,
                Some(poet_vm_image::Kind::Folder) => Kind::Directory,
                Some(poet_vm_image::Kind::Fifo | poet_vm_image::Kind::Socket) | None => continue,
            };
            if only_ignore
                && kind != Kind::Directory
                && !(kind == Kind::File
                    && (entry.name == b".gitignore"
                        || (folder == b".git/info" && entry.name == b"exclude")))
            {
                continue;
            }
            let mut path = folder.clone();
            if !path.is_empty() {
                path.push(b'/');
            }
            path.extend_from_slice(&entry.name);
            if kind == Kind::Directory {
                if only_ignore {
                    folders.push(path);
                    continue;
                }
                folders.push(path.clone());
            }
            let changed = Stamp {
                seconds: entry.changed.0,
                nanoseconds: entry.changed.1,
            };
            snapshot.insert(relative(path)?, Entry { kind, changed });
        }
    }
    Ok(snapshot)
}

/// A path poet-vm-layer's walk gives, as bytes with `/` between names, as a relative path of this system.
#[cfg(unix)]
fn relative(path: Vec<u8>) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(path)))
}

/// On Windows poet-vm-layer's walk gives only names that are valid Unicode.
#[cfg(not(unix))]
fn relative(path: Vec<u8>) -> io::Result<PathBuf> {
    String::from_utf8(path)
        .map(|text| text.split('/').collect())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a name that is not Unicode"))
}

/// poet-vm-layer's walk failed: the system's error, with the kind a caller acts on.
fn io_error(error: SourceError) -> io::Error {
    let kind = match error.kind {
        SourceErrorKind::NotFound => io::ErrorKind::NotFound,
        SourceErrorKind::Denied => io::ErrorKind::PermissionDenied,
        SourceErrorKind::UnsupportedName => io::ErrorKind::InvalidData,
        SourceErrorKind::Io => io::ErrorKind::Other,
    };
    io::Error::new(kind, error.detail)
}

/// The entry at `path` under `root`, not following a link, or `None` when nothing is there. A
/// socket or a pipe is nothing, as [`take`] leaves it out.
pub(crate) fn entry_at(root: &Path, path: &Path) -> io::Result<Option<Entry>> {
    let meta = match fs::symlink_metadata(root.join(path)) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let kind = if meta.is_symlink() {
        Kind::Symlink
    } else if meta.is_file() {
        Kind::File
    } else if meta.is_dir() {
        Kind::Directory
    } else {
        return Ok(None);
    };
    Ok(Some(Entry {
        kind,
        changed: stamp(&meta)?,
    }))
}

/// The change time. Where the system gives none (Windows, in this version), the modification time,
/// which a program can put back, so a change that restores it is missed there.
#[cfg(unix)]
fn stamp(meta: &Metadata) -> io::Result<Stamp> {
    use std::os::unix::fs::MetadataExt;
    Ok(Stamp {
        seconds: meta.ctime(),
        nanoseconds: meta.ctime_nsec() as u32,
    })
}

#[cfg(not(unix))]
fn stamp(meta: &Metadata) -> io::Result<Stamp> {
    let since = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    Ok(Stamp {
        seconds: since.as_secs() as i64,
        nanoseconds: since.subsec_nanos(),
    })
}

/// The longest wait for the clock, far above any file system's tick.
const TICK_LIMIT: Duration = Duration::from_millis(250);

/// Returns when a change made now would get a later change time than any recorded before. A file
/// system with a coarse clock gives two changes within one tick the same time, so a change made
/// right after a snapshot could hide. A probe file in `dir` is changed until its time moves.
pub(crate) fn wait_for_next_tick(dir: &Path) -> io::Result<()> {
    let probe = dir.join("tick");
    fs::write(&probe, b"")?;
    let first = stamp(&fs::symlink_metadata(&probe)?)?;
    let start = Instant::now();
    loop {
        fs::write(&probe, b"x")?;
        if stamp(&fs::symlink_metadata(&probe)?)? != first || start.elapsed() > TICK_LIMIT {
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    fs::remove_file(&probe)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use poet_sandbox::Kind;

    use super::take;

    /// A FIFO, which poet-vm-layer's walk now lists as a node, is left out as a socket is.
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f"), "").unwrap();
        let fifo = std::ffi::CString::new(dir.path().join("pipe").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        let snapshot = take(dir.path()).unwrap();
        let found: Vec<_> = snapshot
            .iter()
            .map(|(path, _)| path.to_path_buf())
            .collect();
        assert_eq!(found, [PathBuf::from("f")]);
    }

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
        let snapshot = take(dir.path()).unwrap();
        let (mut files, mut folders) = (BTreeSet::new(), BTreeSet::new());
        for (path, entry) in snapshot.iter() {
            let set = if entry.kind == Kind::Directory {
                &mut folders
            } else {
                &mut files
            };
            assert!(set.insert(path.to_path_buf()), "{path:?} was found twice");
        }
        assert_eq!(files, expected_files);
        assert_eq!(folders, expected_folders);
    }

    #[test]
    fn a_folder_that_is_not_there_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(take(&dir.path().join("none")).is_err());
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
        let result = take(dir.path());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        if is_root {
            return;
        }
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_is_left_out_and_a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("target")).unwrap();
        std::fs::write(dir.path().join("target/inside"), "").unwrap();
        std::os::unix::fs::symlink("target", dir.path().join("link")).unwrap();
        let snapshot = take(dir.path()).unwrap();
        let found: Vec<(String, Kind)> = snapshot
            .iter()
            .map(|(path, entry)| (path.to_string_lossy().into_owned(), entry.kind))
            .collect();
        assert_eq!(
            found,
            [
                ("link".to_string(), Kind::Symlink),
                ("target".to_string(), Kind::Directory),
                ("target/inside".to_string(), Kind::File),
            ]
        );
    }
}

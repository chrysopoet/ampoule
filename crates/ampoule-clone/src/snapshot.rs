//! Reads a folder into a [`Snapshot`], and waits for the file system's clock to move.

use std::fs::{self, Metadata};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use ampoule_sandbox::{Entry, Kind, Snapshot, Stamp};

/// Every file, link and directory under `root`, by path relative to it; `root` itself is not an
/// entry (ADR 0045). Anything else (a socket, a pipe) is left out. The tree is read by several
/// threads (ADR 0013).
pub(crate) fn take(root: &Path) -> io::Result<Snapshot> {
    let entries = std::sync::Mutex::new(Vec::new());
    let first_error = std::sync::Mutex::new(None);
    ampoule_walk::walk(root, &|path, meta| {
        let kind = if meta.is_symlink() {
            Kind::Symlink
        } else if meta.is_file() {
            Kind::File
        } else if meta.is_dir() {
            Kind::Directory
        } else {
            return;
        };
        match stamp(&meta) {
            Ok(changed) => entries
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push((path, Entry { kind, changed })),
            Err(error) => {
                first_error
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get_or_insert(error);
            }
        }
    })?;
    if let Some(error) = first_error.into_inner().unwrap_or_else(|p| p.into_inner()) {
        return Err(error);
    }
    let mut snapshot = Snapshot::new();
    for (path, entry) in entries.into_inner().unwrap_or_else(|p| p.into_inner()) {
        snapshot.insert(path, entry);
    }
    Ok(snapshot)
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

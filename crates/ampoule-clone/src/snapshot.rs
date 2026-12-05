//! Reads a folder into a [`Snapshot`], and waits for the file system's clock to move.

use std::fs::{self, Metadata};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use ampoule_sandbox::{Entry, Kind, Snapshot, Stamp};

/// Every file and link under `root`, by path relative to it. Directories are walked, not recorded.
/// Anything else (a socket, a pipe) is left out.
pub(crate) fn take(root: &Path) -> io::Result<Snapshot> {
    let mut snapshot = Snapshot::new();
    walk(root, Path::new(""), &mut snapshot)?;
    Ok(snapshot)
}

fn walk(root: &Path, relative: &Path, snapshot: &mut Snapshot) -> io::Result<()> {
    for entry in fs::read_dir(root.join(relative))? {
        let path = relative.join(entry?.file_name());
        let meta = fs::symlink_metadata(root.join(&path))?;
        let kind = if meta.is_dir() {
            walk(root, &path, snapshot)?;
            continue;
        } else if meta.is_symlink() {
            Kind::Symlink
        } else if meta.is_file() {
            Kind::File
        } else {
            continue;
        };
        snapshot.insert(
            path,
            Entry {
                kind,
                changed: stamp(&meta)?,
            },
        );
    }
    Ok(())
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

//! Persisted layer metadata (`state.json`), file locking, session leases, and filesystem stamps.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use poet_sandbox::{Error, IgnoreFile, Pending, Stamp, LAYER_UPPER, LAYER_WORK};
use serde_json::{json, Map, Value as Json};

use super::{LAYER, LOCK, SESSION, STATE};

/// Makes the layer's folders under a workspace's folder `home`.
pub(super) fn make_layer(home: &Path) -> io::Result<()> {
    fs::create_dir_all(home.join(LAYER).join(LAYER_UPPER))?;
    fs::create_dir_all(home.join(LAYER).join(LAYER_WORK))
}

/// What a layer keeps: the caller's folder, its commit, and what a conflict is judged against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct State {
    /// The caller's folder.
    pub source: PathBuf,
    /// Review follows the rules at creation, even across kept sessions.
    pub ignore_files: Vec<IgnoreFile>,
    /// When it was kept, in seconds since the Unix epoch; 0 before.
    pub made: u64,
    /// The caller's `HEAD` commit when the layer was made, for a patch and a branch.
    pub base: Option<String>,
    /// When the latest sandbox session on the layer began.
    pub session_started: Stamp,
    /// For each changed path, the time after which a change of the caller's folder at that path is a
    /// conflict: the start of the session in which the path was first changed, or the caller's own
    /// change time right after the path was applied.
    pub first_seen: BTreeMap<PathBuf, Stamp>,
}

fn stamp_json(stamp: Stamp) -> Json {
    json!([stamp.seconds, stamp.nanoseconds])
}

fn stamp_of(value: &Json) -> Option<Stamp> {
    let pair = value.as_array()?;
    Some(Stamp {
        seconds: pair.first()?.as_i64()?,
        nanoseconds: u32::try_from(pair.get(1)?.as_u64()?).ok()?,
    })
}

impl State {
    pub(super) fn load(home: &Path) -> io::Result<State> {
        let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("state: {what}"));
        let value: Json = serde_json::from_slice(&fs::read(home.join(STATE))?)
            .map_err(|error| bad(&error.to_string()))?;
        let source = value["source"].as_str().ok_or_else(|| bad("no source"))?;
        let mut first_seen = BTreeMap::new();
        if let Some(map) = value["first_seen"].as_object() {
            for (path, stamp) in map {
                first_seen.insert(
                    PathBuf::from(path),
                    stamp_of(stamp).ok_or_else(|| bad("a time"))?,
                );
            }
        }
        Ok(State {
            source: PathBuf::from(source),
            // Older layers have no baseline. Newer host rules cannot hide their changes.
            ignore_files: value
                .get("ignore_files")
                .map(crate::state::read_ignore)
                .transpose()?
                .unwrap_or_default(),
            made: value["made"].as_u64().unwrap_or(0),
            base: value["base"].as_str().map(str::to_string),
            session_started: stamp_of(&value["session_started"])
                .ok_or_else(|| bad("no session start"))?,
            first_seen,
        })
    }

    pub(super) fn save(&self, home: &Path) -> io::Result<()> {
        let mut first_seen = Map::new();
        for (path, stamp) in &self.first_seen {
            first_seen.insert(poet_sandbox::relative_text(path), stamp_json(*stamp));
        }
        let value = json!({
            "source": self.source.to_string_lossy(),
            "ignore_files": crate::state::ignore_json(&self.ignore_files)?,
            "made": self.made,
            "base": self.base,
            "session_started": stamp_json(self.session_started),
            "first_seen": first_seen,
        });
        let path = home.join(STATE);
        let temp = home.join(format!(".{STATE}.tmp"));
        fs::write(
            &temp,
            serde_json::to_vec_pretty(&value).map_err(io::Error::other)?,
        )?;
        fs::rename(temp, path)
    }

    /// The time after which a change of the caller's folder at `path` is a conflict.
    pub(super) fn reference(&self, path: &Path) -> Stamp {
        self.first_seen
            .get(path)
            .copied()
            .unwrap_or(self.session_started)
    }
}

/// Now, by the file system's clock: the change time of a file written in `dir`. Linux stamps a file
/// with a coarse clock that can be behind the system's, so a write just after `now()` could look
/// older than it; the file system's own stamp cannot.
pub(super) fn now_in(dir: &Path) -> Stamp {
    let clock = dir.join("clock");
    let read = fs::write(&clock, b"").and_then(|()| fs::symlink_metadata(&clock));
    let _ = fs::remove_file(&clock);
    read.map_or_else(|_| now(), |meta| stamp(&meta))
}

/// Now, as a stamp.
fn now() -> Stamp {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    Stamp {
        seconds: i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        nanoseconds: since.subsec_nanos(),
    }
}

pub(super) fn now_seconds() -> u64 {
    u64::try_from(now().seconds).unwrap_or(0)
}

/// Holds a lock on a file until dropped.
#[derive(Debug)]
pub(super) struct Locked(pub(super) File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(super) fn lock(home: &Path) -> io::Result<Locked> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join(LOCK))?;
    file.lock()?;
    Ok(Locked(file))
}

/// The session lease of `home`, taken without waiting; `None` when a session holds it.
pub(super) fn take_lease(home: &Path) -> Result<Option<Locked>, Error> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join(SESSION))
        .map_err(Error::WorkspaceFailed)?;
    match file.try_lock() {
        // Release explicitly even if a concurrent process launch retained
        // a duplicate descriptor between fork and exec.
        Ok(()) => Ok(Some(Locked(file))),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(error)) => Err(Error::WorkspaceFailed(error)),
    }
}

#[cfg(unix)]
pub(super) fn set_permissions(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
pub(super) fn set_permissions(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
pub(super) fn stamp(meta: &fs::Metadata) -> Stamp {
    use std::os::unix::fs::MetadataExt;
    Stamp {
        seconds: meta.ctime(),
        nanoseconds: u32::try_from(meta.ctime_nsec()).unwrap_or(0),
    }
}

#[cfg(not(unix))]
pub(super) fn stamp(meta: &fs::Metadata) -> Stamp {
    let since = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .unwrap_or_default();
    Stamp {
        seconds: i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        nanoseconds: since.subsec_nanos(),
    }
}

#[cfg(unix)]
pub(super) fn executable(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| poet_sandbox_upper::guest_permissions(path, &meta) & 0o100 != 0)
}

#[cfg(not(unix))]
pub(super) fn executable(_path: &Path) -> bool {
    false
}

pub(super) fn check_listing(expected: &Pending, now: &Pending) -> Result<(), Error> {
    if expected != now {
        let path = expected
            .seen
            .keys()
            .chain(now.seen.keys())
            .find(|path| expected.seen.get(*path) != now.seen.get(*path))
            .cloned()
            .unwrap_or_else(|| PathBuf::from("."));
        return Err(Error::ChangeMoved { path });
    }
    Ok(())
}

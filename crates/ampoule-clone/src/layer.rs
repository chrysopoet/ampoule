//! A layer reads the caller's folder through a read-only share and writes an overlay's upper
//! folder on this machine. Creation walks the source once to freeze its ignore rules for review.
//! Listings and applies read changes from the upper folder.
//!
//! The upper folder is written by the guest's kernel through the file-sharing server. A special file
//! the guest makes is an empty regular file here, with its real type in [`ampoule_upper::OVERRIDE`]; a deleted path
//! is such a file of the character-device type (a whiteout), and a folder that replaced a deleted one
//! carries [`ampoule_upper::OPAQUE`]. The overlay is mounted with redirects, metadata-only copies and the index off,
//! so nothing else is written.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ampoule_sandbox::{
    is_checkpoint_name, Applied, Change, Changeset, CheckpointInfo, Cloner, Conflicts, Discarded,
    Entry, Error, IgnoreFile, KeptCopies, KeptId, KeptInfo, Kind, Layer, Pending, Refusal, Stamp,
    Workspace, LAYER_UPPER, LAYER_WORK,
};
use serde_json::{json, Map, Value as Json};
use tempfile::TempDir;

use ampoule_upper::{
    classify, guest_permissions, host_permissions, override_mode, set_opaque, set_override,
    write_whiteout, Upper,
};

use crate::{git, sys, write};

/// The layer's folder, under a workspace's own folder.
const LAYER: &str = "layer";
/// Saved checkpoints of a layer's upper folder, under a workspace's own folder.
const CHECKPOINTS: &str = "checkpoints";
/// Metadata file stored alongside each checkpoint's `upper` snapshot.
const CHECKPOINT_META: &str = "meta.json";
/// The state file of a layer.
const STATE: &str = "state.json";
/// The lock every operation that writes the state takes.
const LOCK: &str = "lock";
/// The session lease, locked while a sandbox session runs on a kept layer.
const SESSION: &str = "session";

/// A [`Cloner`] whose workspaces are layers: each is a folder of its own under `base`,
/// made at once whatever the size of the caller's folder.
#[derive(Debug, Clone)]
pub struct LayerCloner {
    base: PathBuf,
    kept: Option<PathBuf>,
}

impl LayerCloner {
    /// A cloner that makes its layers under `base`, which is made if it is not there.
    pub fn new(base: impl Into<PathBuf>) -> LayerCloner {
        LayerCloner {
            base: base.into(),
            kept: None,
        }
    }

    /// This cloner, whose layers are kept in `kept`, the folder of a [`LayerKept`], when
    /// [`Workspace::keep`] is called. `kept` has to be on the same file system as `base`.
    pub fn with_kept(mut self, kept: impl Into<PathBuf>) -> LayerCloner {
        self.kept = Some(kept.into());
        self
    }
}

impl Cloner for LayerCloner {
    fn clone_workspace(&self, source: &Path) -> Result<Box<dyn Workspace>, Error> {
        let failed = Error::WorkspaceCloneFailed;
        if !source.is_dir() {
            return Err(failed(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is not a folder", source.display()),
            )));
        }
        fs::create_dir_all(&self.base).map_err(failed)?;
        let dir = TempDir::with_prefix_in("layer-", &self.base).map_err(failed)?;
        make_layer(dir.path()).map_err(failed)?;
        let entries = crate::snapshot::ignore_entries(source).map_err(failed)?;
        let state = State {
            source: source.to_path_buf(),
            ignore_files: crate::ignore_files(source, &entries).map_err(failed)?,
            made: 0,
            base: git::head_of(source),
            session_started: now_in(dir.path()),
            first_seen: BTreeMap::new(),
        };
        let home = dir.path().to_path_buf();
        Ok(Box::new(LayerWorkspace::new(
            &home,
            Place::Temp {
                dir: Some(dir),
                state: Mutex::new(state),
            },
            self.kept.clone(),
            source,
        )))
    }
}

/// Makes the layer's folders under a workspace's folder `home`.
fn make_layer(home: &Path) -> io::Result<()> {
    fs::create_dir_all(home.join(LAYER).join(LAYER_UPPER))?;
    fs::create_dir_all(home.join(LAYER).join(LAYER_WORK))
}

/// What a layer keeps: the caller's folder, its commit, and what a conflict is judged against.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    /// The caller's folder.
    source: PathBuf,
    /// Review follows the rules at creation, even across kept sessions.
    ignore_files: Vec<IgnoreFile>,
    /// When it was kept, in seconds since the Unix epoch; 0 before.
    made: u64,
    /// The caller's `HEAD` commit when the layer was made, for a patch and a branch.
    base: Option<String>,
    /// When the latest sandbox session on the layer began.
    session_started: Stamp,
    /// For each changed path, the time after which a change of the caller's folder at that path is a
    /// conflict: the start of the session in which the path was first changed, or the caller's own
    /// change time right after the path was applied.
    first_seen: BTreeMap<PathBuf, Stamp>,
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
    fn load(home: &Path) -> io::Result<State> {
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

    fn save(&self, home: &Path) -> io::Result<()> {
        let mut first_seen = Map::new();
        for (path, stamp) in &self.first_seen {
            first_seen.insert(ampoule_sandbox::relative_text(path), stamp_json(*stamp));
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
    fn reference(&self, path: &Path) -> Stamp {
        self.first_seen
            .get(path)
            .copied()
            .unwrap_or(self.session_started)
    }
}

/// Now, by the file system's clock: the change time of a file written in `dir`. Linux stamps a file
/// with a coarse clock that can be behind the system's, so a write just after `now()` could look
/// older than it; the file system's own stamp cannot.
fn now_in(dir: &Path) -> Stamp {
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

fn now_seconds() -> u64 {
    u64::try_from(now().seconds).unwrap_or(0)
}

/// Where a layer lives: a temporary folder removed when it is dropped, or a kept layer's folder.
#[derive(Debug)]
enum Place {
    Temp {
        dir: Option<TempDir>,
        state: Mutex<State>,
    },
    Kept {
        id: KeptId,
        /// The session lease, held while a sandbox session uses this layer.
        session: Option<Locked>,
    },
}

/// A layer over a caller's folder, made by [`LayerCloner`] or opened from [`LayerKept`]. Dropping
/// one that is not kept removes it.
#[derive(Debug)]
pub struct LayerWorkspace {
    /// The workspace's own folder: the layer, the state, the lock.
    home: PathBuf,
    /// The overlay's upper folder.
    upper: PathBuf,
    /// The caller's folder.
    source: PathBuf,
    place: Place,
    reviewed: Option<Pending>,
    kept: Option<PathBuf>,
}

/// Holds a lock on a file until dropped.
#[derive(Debug)]
struct Locked(File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock(home: &Path) -> io::Result<Locked> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join(LOCK))?;
    file.lock()?;
    Ok(Locked(file))
}

/// The session lease of `home`, taken without waiting; `None` when a session holds it.
fn take_lease(home: &Path) -> Result<Option<Locked>, Error> {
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
fn set_permissions(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_permissions(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn stamp(meta: &fs::Metadata) -> Stamp {
    use std::os::unix::fs::MetadataExt;
    Stamp {
        seconds: meta.ctime(),
        nanoseconds: u32::try_from(meta.ctime_nsec()).unwrap_or(0),
    }
}

#[cfg(not(unix))]
fn stamp(meta: &fs::Metadata) -> Stamp {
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
fn lstat(path: &Path) -> io::Result<Option<fs::Metadata>> {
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
fn walk_upper(upper: &Path) -> io::Result<Vec<(PathBuf, Upper, fs::Metadata)>> {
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
fn below(root: &Path, dir: &Path) -> io::Result<Vec<(PathBuf, Kind)>> {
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

/// The changes of the layer: read from its upper folder, with the caller's folder for what each
/// path was. Each listed path comes with its entry in the upper folder, so an apply writes what was
/// listed and nothing newer.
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
fn changes(upper: &Path, source: &Path, reference: &dyn Fn(&Path) -> Stamp) -> io::Result<Pending> {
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
fn changed_after(source: &Path, path: &Path, reference: Stamp) -> io::Result<bool> {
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
fn write_one(upper: &Path, source: &Path, change: &Change, deleted: bool) -> io::Result<()> {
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
fn remove_upper(upper: &Path, path: &Path) -> io::Result<()> {
    let target = upper.join(path);
    match lstat(&target)? {
        Some(meta) if meta.is_dir() => fs::remove_dir_all(target),
        Some(_) => fs::remove_file(target),
        None => Ok(()),
    }
}

/// Copies `path` of the caller's folder into the upper folder, for a path hidden by an opaque
/// folder, so a discard shows the caller's version again.
fn copy_into_upper(upper: &Path, source: &Path, path: &Path) -> io::Result<()> {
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

/// Copies an overlay upper directory tree, preferring APFS copy-on-write cloning and falling
/// back to a recursive copy that preserves whiteouts, opaque folders, override modes and symlinks.
fn copy_upper_tree(from: &Path, to: &Path) -> io::Result<()> {
    if sys::clone_tree(from, to).is_ok() {
        return Ok(());
    }
    copy_upper_dir(from, to)
}

fn copy_upper_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let from_meta = fs::symlink_metadata(from)?;
    set_permissions(to, host_permissions(&from_meta))?;
    if let Some((Upper::Directory { opaque: true }, _)) = classify(from)? {
        let _ = set_opaque(to);
    }
    if let Some(mode) = override_mode(from) {
        let _ = set_override(to, mode);
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let Some((kind, _)) = classify(&src)? else {
            continue;
        };
        match kind {
            Upper::Whiteout => write_whiteout(&dst)?,
            Upper::Symlink => sys::symlink(&fs::read_link(&src)?, &dst)?,
            Upper::Directory { .. } => copy_upper_dir(&src, &dst)?,
            Upper::File => {
                sys::copy_shared(&src, &dst)?;
                if let Some(mode) = override_mode(&src) {
                    let _ = set_override(&dst, mode);
                }
            }
        }
    }
    Ok(())
}

/// Stamps every entry in a restored upper tree with the current time so a live guest refresh
/// detects rewound files even when their byte length matches the pre-rewind file.
fn touch_upper_tree(root: &Path) -> io::Result<()> {
    let mut dirs = vec![root.to_path_buf()];
    let mut all = Vec::new();
    while let Some(dir) = dirs.pop() {
        all.push(dir.clone());
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                dirs.push(path);
            } else {
                all.push(path);
            }
        }
    }
    // Touch leaves before their parent directories so parent mtimes remain current too.
    for path in all.into_iter().rev() {
        let _ = sys::touch_no_follow(&path);
    }
    Ok(())
}

fn validate_checkpoint_name(name: &str) -> Result<(), Error> {
    if is_checkpoint_name(name) {
        Ok(())
    } else {
        Err(Error::CheckpointInvalid {
            name: name.to_string(),
        })
    }
}

fn write_checkpoint_meta(dir: &Path, info: &CheckpointInfo) -> io::Result<()> {
    let value = json!({
        "name": info.name,
        "made": info.made,
        "pending": info.pending,
    });
    fs::write(
        dir.join(CHECKPOINT_META),
        serde_json::to_vec_pretty(&value).map_err(io::Error::other)?,
    )
}

fn read_checkpoint_meta(dir: &Path, fallback_name: &str) -> io::Result<CheckpointInfo> {
    let value: Json = serde_json::from_slice(&fs::read(dir.join(CHECKPOINT_META))?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(CheckpointInfo {
        name: value["name"].as_str().unwrap_or(fallback_name).to_string(),
        made: value["made"].as_u64().unwrap_or(0),
        pending: usize::try_from(value["pending"].as_u64().unwrap_or(0)).unwrap_or(0),
    })
}

impl LayerWorkspace {
    fn export_patch(&self, changes: &Changeset) -> Result<String, Error> {
        let base = self.base()?;
        let upper = self.upper.clone();
        git::patch(
            &self.upper,
            &self.source.join(".git").join("objects"),
            &base,
            changes,
            &|path| executable(&upper.join(path)),
        )
    }

    fn new(home: &Path, place: Place, kept: Option<PathBuf>, source: &Path) -> LayerWorkspace {
        LayerWorkspace {
            home: home.to_path_buf(),
            upper: home.join(LAYER).join(LAYER_UPPER),
            source: source.to_path_buf(),
            place,
            reviewed: None,
            kept,
        }
    }

    fn check_review(&self, now: &Pending) -> Result<(), Error> {
        if let Some(expected) = &self.reviewed {
            check_listing(expected, now)?;
        }
        Ok(())
    }

    /// Runs `work` on the state; a kept layer's is read and written back under its lock.
    fn with_state<T>(&self, work: impl FnOnce(&mut State) -> Result<T, Error>) -> Result<T, Error> {
        let failed = Error::WorkspaceFailed;
        match &self.place {
            Place::Temp { state, .. } => work(&mut state.lock().unwrap_or_else(|p| p.into_inner())),
            Place::Kept { .. } => {
                let _lock = lock(&self.home).map_err(failed)?;
                let mut state = State::load(&self.home).map_err(failed)?;
                let before = state.clone();
                let result = work(&mut state)?;
                if state != before {
                    state.save(&self.home).map_err(failed)?;
                }
                Ok(result)
            }
        }
    }

    /// The session lease of a kept layer, taken for a write into it: refused with
    /// [`Error::KeptCopyBusy`] while a sandbox session holds it.
    fn lease(&self) -> Result<Option<Locked>, Error> {
        match &self.place {
            Place::Temp { .. } => Ok(None),
            Place::Kept { id, .. } => take_lease(&self.home)?
                .map(Some)
                .ok_or_else(|| Error::KeptCopyBusy { id: id.to_string() }),
        }
    }

    /// Takes the session lease unless this handle already holds it (an active session running on
    /// this kept copy). Refuses with [`Error::KeptCopyBusy`] when another session holds it.
    fn lease_if_unheld(&self) -> Result<Option<Locked>, Error> {
        match &self.place {
            Place::Temp { .. } => Ok(None),
            Place::Kept {
                session: Some(_), ..
            } => Ok(None),
            Place::Kept { id, session: None } => take_lease(&self.home)?
                .map(Some)
                .ok_or_else(|| Error::KeptCopyBusy { id: id.to_string() }),
        }
    }

    /// Records, for every changed path that has none, the start of the current session as the time
    /// after which a change of the caller's folder at that path is a conflict.
    fn record_first_seen(&self) -> Result<(), Error> {
        self.with_state(|state| {
            let pending = changes(&self.upper, &self.source, &|path| state.reference(path))
                .map_err(Error::WorkspaceFailed)?;
            for path in pending.changeset.paths() {
                let started = state.session_started;
                state
                    .first_seen
                    .entry(path.to_path_buf())
                    .or_insert(started);
            }
            Ok(())
        })
    }
}

impl Workspace for LayerWorkspace {
    fn root(&self) -> &Path {
        &self.upper
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer {
            lower: self.source.clone(),
            dir: self.home.join(LAYER),
        })
    }

    fn hold(&self) -> Result<Box<dyn Send>, Error> {
        Ok(Box::new(self.lease()?))
    }

    fn list(&self) -> Result<Pending, Error> {
        self.with_state(|state| {
            changes(&self.upper, &self.source, &|path| state.reference(path))
                .map_err(Error::WorkspaceFailed)
        })
    }

    fn apply(&mut self, pending: &Pending) -> Result<Applied, Error> {
        let failed = Error::WorkspaceFailed;
        let (upper, source) = (self.upper.clone(), self.source.clone());
        self.with_state(|state| {
            let now = changes(&upper, &source, &|path| state.reference(path)).map_err(failed)?;
            self.check_review(&now)?;
            let listed = now.changeset.only(&pending.changeset);
            let mut written = Changeset::default();
            let mut refused = Vec::new();
            let mut order: Vec<(Change, bool)> = listed
                .added
                .iter()
                .chain(&listed.changed)
                .map(|change| (change.clone(), false))
                .collect();
            order.sort_by(|a, b| a.0.path.cmp(&b.0.path));
            // Looked up once per path: a scan of every added path for each one is quadratic in the
            // size of the tree, which an install's tree can be in the tens of thousands.
            let added: BTreeSet<&Path> = listed.added.iter().map(|c| c.path.as_path()).collect();
            let mut deleted: Vec<(Change, bool)> = listed
                .deleted
                .iter()
                .map(|change| (change.clone(), true))
                .collect();
            // Children go before their folder.
            deleted.sort_by(|a, b| b.0.path.cmp(&a.0.path));
            order.extend(deleted);
            // First what each path's own state refuses.
            let mut refusals: BTreeMap<PathBuf, Error> = BTreeMap::new();
            for (change, _) in &order {
                let path = &change.path;
                let was = pending.seen.get(path).copied().flatten();
                let is = now.seen.get(path).copied().flatten();
                let moved = match (was, is) {
                    (None, None) => false,
                    (Some(a), Some(b)) => !a.same_as(&b),
                    _ => true,
                };
                if moved || !pending.seen.contains_key(path) {
                    let error = Error::ChangeMoved { path: path.clone() };
                    refusals.insert(path.clone(), error);
                } else if changed_after(&source, path, state.reference(path)).map_err(failed)? {
                    let error = Error::WorkspaceChanged { path: path.clone() };
                    refusals.insert(path.clone(), error);
                }
            }
            // Then a folder of the caller's that the apply would empty, while it holds what this
            // apply does not delete: an apply never removes what the copy did not see. The deepest
            // go first, so a refused path keeps every folder above it.
            let deleting: BTreeSet<&Path> =
                listed.deleted.iter().map(|c| c.path.as_path()).collect();
            let mut emptied: Vec<&Change> = listed
                .deleted
                .iter()
                .chain(listed.changed.iter().filter(|c| c.kind != Kind::Directory))
                .collect();
            emptied.sort_by(|a, b| b.path.cmp(&a.path));
            for change in emptied {
                let folder = lstat(&source.join(&change.path))
                    .map_err(failed)?
                    .is_some_and(|meta| meta.is_dir());
                if refusals.contains_key(&change.path) || !folder {
                    continue;
                }
                let left = below(&source, &change.path)
                    .map_err(failed)?
                    .into_iter()
                    .map(|(path, _)| path)
                    .filter(|path| {
                        !deleting.contains(path.as_path()) || refusals.contains_key(path)
                    })
                    .min();
                if let Some(left) = left {
                    let error = Error::WorkspaceChanged { path: left };
                    refusals.insert(change.path.clone(), error);
                }
            }
            for (change, is_deleted) in order {
                let path = change.path.clone();
                if let Some(error) = refusals.remove(&path) {
                    refused.push(Refusal { path, error });
                    continue;
                }
                write_one(&upper, &source, &change, is_deleted).map_err(failed)?;
                // What was written is now the caller's; a later change of theirs is a conflict.
                match lstat(&source.join(&path)).map_err(failed)? {
                    Some(meta) => {
                        state.first_seen.insert(path.clone(), stamp(&meta));
                    }
                    None => {
                        state.first_seen.remove(&path);
                    }
                }
                let list = if is_deleted {
                    &mut written.deleted
                } else if added.contains(path.as_path()) {
                    &mut written.added
                } else {
                    &mut written.changed
                };
                list.push(change);
            }
            for list in [
                &mut written.added,
                &mut written.changed,
                &mut written.deleted,
            ] {
                list.sort_by(|a, b| a.path.cmp(&b.path));
            }
            refused.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(Applied { written, refused })
        })
    }

    fn discard(
        &mut self,
        changes_wanted: &Changeset,
        conflicts: Conflicts,
    ) -> Result<Discarded, Error> {
        let failed = Error::WorkspaceFailed;
        // The layer is written, so no session may open on it while this runs.
        let _lease = self.lease()?;
        let (upper, source) = (self.upper.clone(), self.source.clone());
        self.with_state(|state| {
            let now = changes(&upper, &source, &|path| state.reference(path)).map_err(failed)?;
            self.check_review(&now)?;
            let wanted: Vec<&Path> = changes_wanted.paths().collect();
            let mut paths: Vec<PathBuf> = now
                .changeset
                .paths()
                .filter(|path| wanted.iter().any(|w| path.starts_with(w)))
                .map(Path::to_path_buf)
                .collect();
            paths.sort();
            let mut taken = Vec::new();
            let mut skipped = Vec::new();
            for path in paths {
                let conflict =
                    changed_after(&source, &path, state.reference(&path)).map_err(failed)?;
                if conflict && conflicts == Conflicts::Skip {
                    skipped.push(path);
                } else {
                    taken.push(path);
                }
            }
            for path in &taken {
                if lstat(&upper.join(path)).map_err(failed)?.is_some() {
                    remove_upper(&upper, path).map_err(failed)?;
                } else if !taken.iter().any(|t| t != path && path.starts_with(t)) {
                    // Deleted under an opaque folder: the caller's version is put back above it.
                    copy_into_upper(&upper, &source, path).map_err(failed)?;
                }
                // The caller's present version is the starting point now; a later change of
                // theirs is a conflict.
                match lstat(&source.join(path)).map_err(failed)? {
                    Some(meta) => {
                        state.first_seen.insert(path.clone(), stamp(&meta));
                    }
                    None => {
                        state.first_seen.remove(path);
                    }
                }
            }
            let discarded = Changeset {
                added: keep_paths(&now.changeset.added, &taken),
                changed: keep_paths(&now.changeset.changed, &taken),
                deleted: keep_paths(&now.changeset.deleted, &taken),
            };
            Ok(Discarded { discarded, skipped })
        })
    }

    fn patch(&self) -> Result<String, Error> {
        self.export_patch(&self.changes()?)
    }

    fn patch_only(&self, wanted: &Changeset) -> Result<String, Error> {
        self.export_patch(&self.changes()?.only(wanted))
    }

    fn branch(&self, name: &str) -> Result<String, Error> {
        let base = self.base()?;
        let changes = self.list()?.changeset;
        let upper = self.upper.clone();
        git::branch(
            &self.upper,
            &self.source.join(".git").join("objects"),
            &base,
            &changes,
            &self.source,
            name,
            &|path| executable(&upper.join(path)),
        )
    }

    fn ignore_files(&self) -> Result<Vec<IgnoreFile>, Error> {
        // Only the folders above a change can hold an ignore file that speaks of it.
        let mut folders = BTreeSet::from([PathBuf::new()]);
        for (path, ..) in walk_upper(&self.upper).map_err(Error::WorkspaceFailed)? {
            for folder in path.ancestors().skip(1) {
                folders.insert(folder.to_path_buf());
            }
        }
        self.with_state(|state| {
            Ok(state
                .ignore_files
                .iter()
                .filter(|file| folders.contains(&file.dir))
                .cloned()
                .collect())
        })
    }

    fn drop_seeds(&mut self, paths: &[String]) -> Result<(), Error> {
        let failed = Error::WorkspaceFailed;
        let _lease = self.lease()?;
        let (upper, source) = (self.upper.clone(), self.source.clone());
        self.with_state(|state| {
            for seed in paths {
                let seed = Path::new(seed);
                // Every folder on the way must be one of the layer: a link the guest made there
                // would lead out of the upper folder.
                let mut on_the_way = upper.clone();
                let mut layer_folders = true;
                for part in seed.parent().into_iter().flat_map(Path::components) {
                    on_the_way.push(part);
                    match lstat(&on_the_way).map_err(failed)? {
                        Some(meta) if meta.is_dir() => {}
                        _ => {
                            layer_folders = false;
                            break;
                        }
                    }
                }
                if !layer_folders {
                    continue;
                }
                remove_upper(&upper, seed).map_err(failed)?;
                state.first_seen.retain(|path, _| !path.starts_with(seed));
                // The folders made only to hold it: empty, and not the caller's.
                let mut folder = seed.parent();
                while let Some(at) = folder.filter(|at| !at.as_os_str().is_empty()) {
                    let empty = fs::read_dir(upper.join(at))
                        .map_err(failed)?
                        .next()
                        .is_none();
                    if !empty || lstat(&source.join(at)).map_err(failed)?.is_some() {
                        break;
                    }
                    fs::remove_dir(upper.join(at)).map_err(failed)?;
                    state.first_seen.remove(at);
                    folder = at.parent();
                }
            }
            Ok(())
        })
    }

    fn keep(&mut self) -> Result<KeptId, Error> {
        let failed = Error::WorkspaceFailed;
        self.record_first_seen()?;
        let (dir, state) = match &mut self.place {
            Place::Kept { id, .. } => return Ok(id.clone()),
            Place::Temp { dir, state } => (dir, state),
        };
        let base = self.kept.clone().ok_or_else(|| {
            failed(io::Error::other(
                "this workspace has no place to be kept in",
            ))
        })?;
        fs::create_dir_all(&base).map_err(failed)?;
        let id = KeptId::new_random();
        let target = base.join(id.as_str());
        let temp = dir
            .take()
            .ok_or_else(|| failed(io::Error::other("the layer is gone")))?;
        let from = temp.keep();
        if let Err(error) = fs::rename(&from, &target) {
            *dir = TempDir::with_prefix_in("gone-", from.parent().unwrap_or(&from)).ok();
            let _ = fs::remove_dir_all(&from);
            return Err(failed(error));
        }
        let mut state = state.get_mut().unwrap_or_else(|p| p.into_inner()).clone();
        state.made = now_seconds();
        state.save(&target).map_err(failed)?;
        self.home = target.clone();
        self.upper = target.join(LAYER).join(LAYER_UPPER);
        self.place = Place::Kept {
            id: id.clone(),
            session: None,
        };
        Ok(id)
    }

    fn checkpoint(&self, name: &str) -> Result<CheckpointInfo, Error> {
        validate_checkpoint_name(name)?;
        let failed = Error::WorkspaceFailed;
        let _lease = self.lease_if_unheld()?;
        self.with_state(|state| {
            let pending = changes(&self.upper, &self.source, &|path| state.reference(path))
                .map_err(failed)?
                .changeset
                .len();
            let root = self.home.join(CHECKPOINTS);
            fs::create_dir_all(&root).map_err(failed)?;
            let staging = TempDir::with_prefix_in(".checkpoint-", &root).map_err(failed)?;
            let staged_upper = staging.path().join(LAYER_UPPER);
            copy_upper_tree(&self.upper, &staged_upper).map_err(failed)?;
            let info = CheckpointInfo {
                name: name.to_string(),
                made: now_seconds(),
                pending,
            };
            write_checkpoint_meta(staging.path(), &info).map_err(failed)?;
            let target = root.join(name);
            let old = if target.exists() {
                let backup = root.join(format!(".old-{name}-{}", now_seconds()));
                let _ = fs::remove_dir_all(&backup);
                fs::rename(&target, &backup).map_err(failed)?;
                Some(backup)
            } else {
                None
            };
            let staged_dir = staging.keep();
            if let Err(error) = fs::rename(&staged_dir, &target) {
                let _ = fs::remove_dir_all(&staged_dir);
                if let Some(backup) = old {
                    let _ = fs::rename(&backup, &target);
                }
                return Err(failed(error));
            }
            if let Some(backup) = old {
                let _ = fs::remove_dir_all(&backup);
            }
            Ok(info)
        })
    }

    fn checkpoints(&self) -> Result<Vec<CheckpointInfo>, Error> {
        let failed = Error::WorkspaceFailed;
        let root = self.home.join(CHECKPOINTS);
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(failed(error)),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') || !is_checkpoint_name(name) {
                continue;
            }
            let dir = entry.path();
            if !dir.join(LAYER_UPPER).is_dir() {
                continue;
            }
            let info = match read_checkpoint_meta(&dir, name) {
                Ok(info) => info,
                Err(_) => CheckpointInfo {
                    name: name.to_string(),
                    made: 0,
                    pending: 0,
                },
            };
            found.push(info);
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(found)
    }

    fn rewind(&mut self, name: &str) -> Result<CheckpointInfo, Error> {
        validate_checkpoint_name(name)?;
        let failed = Error::WorkspaceFailed;
        let _lease = self.lease_if_unheld()?;
        let (upper, source, layer_dir) = (
            self.upper.clone(),
            self.source.clone(),
            self.home.join(LAYER),
        );
        let checkpoint_dir = self.home.join(CHECKPOINTS).join(name);
        let saved_upper = checkpoint_dir.join(LAYER_UPPER);
        self.with_state(|state| {
            if !saved_upper.is_dir() {
                return Err(Error::CheckpointUnknown {
                    name: name.to_string(),
                });
            }
            let staging = TempDir::with_prefix_in(".rewind-", &layer_dir).map_err(failed)?;
            let staged_upper = staging.path().join(LAYER_UPPER);
            copy_upper_tree(&saved_upper, &staged_upper).map_err(failed)?;
            touch_upper_tree(&staged_upper).map_err(failed)?;
            let backup = layer_dir.join(format!(".upper-old-{}", now_seconds()));
            let _ = fs::remove_dir_all(&backup);
            fs::rename(&upper, &backup).map_err(failed)?;
            if let Err(error) = fs::rename(&staged_upper, &upper) {
                let _ = fs::rename(&backup, &upper);
                return Err(failed(error));
            }
            let _ = fs::remove_dir_all(&backup);
            let work = layer_dir.join(LAYER_WORK);
            let _ = fs::remove_dir_all(&work);
            fs::create_dir_all(&work).map_err(failed)?;
            let now_pending = changes(&upper, &source, &|path| state.reference(path))
                .map_err(failed)?
                .changeset;
            let live_paths: BTreeSet<PathBuf> =
                now_pending.paths().map(Path::to_path_buf).collect();
            state.first_seen.retain(|path, _| live_paths.contains(path));
            let started = state.session_started;
            for path in live_paths {
                state.first_seen.entry(path).or_insert(started);
            }
            let meta = read_checkpoint_meta(&checkpoint_dir, name).unwrap_or(CheckpointInfo {
                name: name.to_string(),
                made: 0,
                pending: now_pending.len(),
            });
            Ok(CheckpointInfo {
                name: meta.name,
                made: meta.made,
                pending: now_pending.len(),
            })
        })
    }

    fn end_session(&mut self) {
        let _ = self.record_first_seen();
        if let Place::Kept { session, .. } = &mut self.place {
            *session = None;
        }
    }

    fn delete(self: Box<Self>) -> Result<(), Error> {
        match self.place {
            Place::Temp { dir: Some(dir), .. } => {
                crate::close_temp_dir(dir).map_err(Error::WorkspaceFailed)
            }
            Place::Temp { dir: None, .. } | Place::Kept { .. } => Ok(()),
        }
    }
}

impl LayerWorkspace {
    /// The base commit, for a patch or a branch.
    fn base(&self) -> Result<String, Error> {
        let base = self.with_state(|state| Ok(state.base.clone()))?;
        match base {
            Some(base) if self.source.join(".git").exists() => Ok(base),
            _ => Err(Error::NotARepository),
        }
    }
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| guest_permissions(path, &meta) & 0o100 != 0)
}

#[cfg(not(unix))]
fn executable(_path: &Path) -> bool {
    false
}

fn keep_paths(list: &[Change], paths: &[PathBuf]) -> Vec<Change> {
    list.iter()
        .filter(|change| paths.binary_search(&change.path).is_ok())
        .cloned()
        .collect()
}

/// The store of kept layers in one folder: each is `<id>/layer`, beside its
/// state, its lock and its session lease.
#[derive(Debug, Clone)]
pub struct LayerKept {
    base: PathBuf,
}

fn check_listing(expected: &Pending, now: &Pending) -> Result<(), Error> {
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

impl LayerKept {
    /// Check the entire reviewed listing under the mutation lock before applying or discarding.
    pub fn open_reviewed(
        &self,
        id: &KeptId,
        expected: Pending,
    ) -> Result<Box<dyn Workspace>, Error> {
        let mut copy = self.workspace(id, None)?;
        copy.reviewed = Some(expected);
        Ok(Box::new(copy))
    }

    /// Remove a copy only if its locked listing still matches the review.
    pub fn delete_reviewed(&self, id: &KeptId, expected: &Pending) -> Result<(), Error> {
        self.remove_copy(id, Some(expected))
    }

    fn remove_copy(&self, id: &KeptId, expected: Option<&Pending>) -> Result<(), Error> {
        let home = self.home(id)?;
        let _lock = lock(&home).map_err(Error::WorkspaceFailed)?;
        let Some(lease) = take_lease(&home)? else {
            return Err(Error::KeptCopyBusy { id: id.to_string() });
        };
        if let Some(expected) = expected {
            let state = State::load(&home).map_err(Error::WorkspaceFailed)?;
            let now = changes(
                &home.join(LAYER).join(LAYER_UPPER),
                &state.source,
                &|path| state.reference(path),
            )
            .map_err(Error::WorkspaceFailed)?;
            check_listing(expected, &now)?;
        }
        drop(lease);
        let gone = self.base.join(format!(".deleting-{id}"));
        fs::rename(&home, &gone).map_err(Error::WorkspaceFailed)?;
        crate::remove_dir_all(&gone).map_err(Error::WorkspaceFailed)
    }

    /// The store in `base`, which is made when a layer is first kept.
    pub fn new(base: impl Into<PathBuf>) -> LayerKept {
        LayerKept { base: base.into() }
    }

    fn home(&self, id: &KeptId) -> Result<PathBuf, Error> {
        let home = self.base.join(id.as_str());
        if home.join(LAYER).join(LAYER_UPPER).is_dir() {
            Ok(home)
        } else {
            Err(Error::KeptCopyUnknown { id: id.to_string() })
        }
    }

    fn workspace(&self, id: &KeptId, session: Option<Locked>) -> Result<LayerWorkspace, Error> {
        let home = self.home(id)?;
        let state = {
            let _lock = lock(&home).map_err(Error::WorkspaceFailed)?;
            State::load(&home).map_err(Error::WorkspaceFailed)?
        };
        Ok(LayerWorkspace::new(
            &home,
            Place::Kept {
                id: id.clone(),
                session,
            },
            Some(self.base.clone()),
            &state.source,
        ))
    }
}

impl KeptCopies for LayerKept {
    fn list(&self) -> Result<Vec<KeptInfo>, Error> {
        let entries = match fs::read_dir(&self.base) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(error) => return Err(Error::WorkspaceFailed(error)),
        };
        let mut found = vec![];
        for entry in entries {
            let entry = entry.map_err(Error::WorkspaceFailed)?;
            let Some(id) = entry.file_name().to_str().and_then(KeptId::parse) else {
                continue;
            };
            // A folder of another kind of kept copy is not read: its state can be very large.
            if let Ok(info) = self.info(&id) {
                found.push(info);
            }
        }
        found.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(found)
    }

    fn info(&self, id: &KeptId) -> Result<KeptInfo, Error> {
        let unknown = || Error::KeptCopyUnknown { id: id.to_string() };
        let home = self.home(id)?;
        // A folder still being made has no state yet, and is not a kept layer.
        let state = State::load(&home).map_err(|_| unknown())?;
        Ok(KeptInfo {
            id: id.clone(),
            source: state.source,
            made: state.made,
        })
    }

    fn open(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error> {
        Ok(Box::new(self.workspace(id, None)?))
    }

    fn open_for_session(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error> {
        let home = self.home(id)?;
        let Some(mut lease) = take_lease(&home)? else {
            return Err(Error::KeptCopyBusy { id: id.to_string() });
        };
        use std::io::Write;
        let _ = lease.0.set_len(0);
        let _ = writeln!(lease.0, "{} {}", std::process::id(), now_seconds());
        {
            let _lock = lock(&home).map_err(Error::WorkspaceFailed)?;
            let mut state = State::load(&home).map_err(Error::WorkspaceFailed)?;
            state.session_started = now_in(&home);
            state.save(&home).map_err(Error::WorkspaceFailed)?;
        }
        Ok(Box::new(self.workspace(id, Some(lease))?))
    }

    fn delete(&self, id: &KeptId) -> Result<(), Error> {
        self.remove_copy(id, None)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    struct Scratch {
        _dir: TempDir,
        source: PathBuf,
        base: PathBuf,
        kept: PathBuf,
    }

    fn scratch() -> Scratch {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("project");
        put(&source, "src/main.rs", "fn main() {}\n");
        put(&source, "README.md", "readme\n");
        put(&source, "old.txt", "old\n");
        put(&source, "gone/a.txt", "a\n");
        put(&source, "gone/deep/b.txt", "b\n");
        put(&source, "redo/x.txt", "x\n");
        put(&source, "redo/y.txt", "y\n");
        Scratch {
            source,
            base: dir.path().join("layers"),
            kept: dir.path().join("kept"),
            _dir: dir,
        }
    }

    fn put(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Writes a file into the upper folder as the guest's kernel does through the server.
    fn guest_file(upper: &Path, path: &str, text: &str, mode: u32) {
        put(upper, path, text);
        set_permissions(&upper.join(path), 0o600).unwrap();
        mark(&upper.join(path), mode);
    }

    fn guest_dir(upper: &Path, path: &str, opaque: bool) {
        fs::create_dir_all(upper.join(path)).unwrap();
        mark(&upper.join(path), 0o040_755);
        if opaque {
            ampoule_upper::set_opaque(&upper.join(path)).unwrap();
        }
    }

    fn whiteout(upper: &Path, path: &str) {
        put(upper, path, "");
        ampoule_upper::write_whiteout(&upper.join(path)).unwrap();
    }

    fn mark(path: &Path, mode: u32) {
        ampoule_upper::set_override(path, mode).unwrap();
    }

    fn names(list: &[Change]) -> Vec<String> {
        list.iter()
            .map(|change| ampoule_sandbox::relative_text(&change.path))
            .collect()
    }

    /// A command's work, as the overlay leaves it in the upper folder.
    fn work(upper: &Path) {
        guest_file(upper, "src/main.rs", "fn main() { run() }\n", 0o100_644);
        guest_file(upper, "README.md", "readme\n", 0o100_644);
        guest_file(upper, "new/n.txt", "n\n", 0o100_755);
        guest_dir(upper, "new", false);
        whiteout(upper, "old.txt");
        whiteout(upper, "gone");
        guest_dir(upper, "redo", true);
        guest_file(upper, "redo/x.txt", "x2\n", 0o100_644);
    }

    #[test]
    fn a_layer_is_made_without_reading_the_project_and_lists_nothing() {
        let s = scratch();
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        let layer = workspace.layer().unwrap();
        assert_eq!(layer.lower, s.source);
        assert!(layer.dir.join(LAYER_UPPER).is_dir() && layer.dir.join(LAYER_WORK).is_dir());
        assert_eq!(workspace.root(), layer.dir.join(LAYER_UPPER));
        assert!(workspace.list().unwrap().changeset.is_empty());
    }

    #[test]
    fn the_changes_are_read_from_the_upper_folder_with_the_right_kinds() {
        let s = scratch();
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let set = workspace.list().unwrap().changeset;
        assert_eq!(names(&set.added), ["new", "new/n.txt"]);
        assert_eq!(
            names(&set.changed),
            ["redo/x.txt", "src/main.rs"],
            "README.md was copied up unchanged"
        );
        assert_eq!(
            names(&set.deleted),
            [
                "gone",
                "gone/a.txt",
                "gone/deep",
                "gone/deep/b.txt",
                "old.txt",
                "redo/y.txt"
            ]
        );
        assert_eq!(set.deleted[0].kind, Kind::Directory);
        assert_eq!(set.added[0].kind, Kind::Directory);
    }

    /// A folder the guest made where the project has a file is one change, and what the guest put
    /// in it is added, though the project's path to it runs through a file.
    #[test]
    fn a_folder_made_where_the_project_has_a_file_lists_what_it_holds_as_added() {
        let s = scratch();
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        guest_dir(workspace.root(), "old.txt", true);
        guest_file(workspace.root(), "old.txt/in.txt", "in\n", 0o100_644);
        let set = workspace.list().unwrap().changeset;
        assert_eq!(names(&set.changed), ["old.txt"]);
        assert_eq!(set.changed[0].kind, Kind::Directory);
        assert_eq!(names(&set.added), ["old.txt/in.txt"]);
    }

    /// A folder the guest replaced by a file lists what it held as deleted, and an apply does not
    /// remove the folder while it holds a file the project added in it meanwhile.
    #[test]
    fn a_folder_replaced_by_a_file_deletes_only_what_the_copy_saw() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(workspace.root(), "redo", "now a file\n", 0o100_644);
        let set = workspace.list().unwrap().changeset;
        assert_eq!(names(&set.changed), ["redo"]);
        assert_eq!(names(&set.deleted), ["redo/x.txt", "redo/y.txt"]);
        put(&s.source, "redo/mine.txt", "mine\n");
        let pending = workspace.list().unwrap();
        assert_eq!(
            names(&pending.changeset.deleted),
            ["redo/x.txt", "redo/y.txt"]
        );
        let applied = workspace.apply(&pending).unwrap();
        let refused: Vec<String> = applied
            .refused
            .iter()
            .map(|refusal| ampoule_sandbox::relative_text(&refusal.path))
            .collect();
        assert_eq!(refused, ["redo"]);
        assert_eq!(
            fs::read_to_string(s.source.join("redo/mine.txt")).unwrap(),
            "mine\n"
        );
    }

    #[test]
    fn an_apply_writes_exactly_the_changes_with_the_guests_modes_and_leaves_nothing_listed() {
        use std::os::unix::fs::PermissionsExt;
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let pending = workspace.list().unwrap();
        let applied = workspace.apply(&pending).unwrap();
        assert!(applied.refused.is_empty(), "{:?}", applied.refused);
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "fn main() { run() }\n"
        );
        assert_eq!(
            fs::read_to_string(s.source.join("redo/x.txt")).unwrap(),
            "x2\n"
        );
        let mode = fs::metadata(s.source.join("new/n.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        for gone in ["old.txt", "gone", "redo/y.txt"] {
            assert!(!s.source.join(gone).exists(), "{gone}");
        }
        assert!(workspace.list().unwrap().changeset.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn staging_restores_guest_modes_without_copying_overlay_attributes() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        for (name, mode) in [("private", 0o600), ("shared", 0o666), ("run", 0o751)] {
            guest_file(workspace.root(), name, "data", 0o100000 | mode);
        }
        let listed = workspace.list().unwrap();
        let result = workspace.apply(&listed).unwrap();
        assert!(result.refused.is_empty());
        assert_eq!(result.written, listed.changeset);
        for (name, mode) in [("private", 0o600), ("shared", 0o666), ("run", 0o751)] {
            let path = s.source.join(name);
            assert_eq!(host_permissions(&fs::metadata(&path).unwrap()), mode);
            assert_eq!(ampoule_upper::override_mode(&path), None);
            assert_eq!(fs::read(path).unwrap(), b"data");
        }
    }

    #[test]
    fn a_path_the_project_changed_during_the_session_is_refused_and_the_others_are_written() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let pending = workspace.list().unwrap();
        put(&s.source, "src/main.rs", "the user's edit\n");
        let applied = workspace.apply(&pending).unwrap();
        assert_eq!(applied.refused.len(), 1);
        assert_eq!(
            applied.refused[0].error.code(),
            ampoule_sandbox::ErrorCode::WorkspaceChanged
        );
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "the user's edit\n"
        );
        assert!(s.source.join("new/n.txt").exists());
    }

    #[test]
    fn a_path_changed_in_the_layer_since_it_was_listed_is_refused_as_moved() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let pending = workspace.list().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        guest_file(workspace.root(), "src/main.rs", "newer\n", 0o100_644);
        let applied = workspace.apply(&pending).unwrap();
        let codes: Vec<_> = applied.refused.iter().map(|r| r.error.code()).collect();
        assert_eq!(codes, [ampoule_sandbox::ErrorCode::ChangeMoved]);
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "fn main() {}\n"
        );
    }

    #[test]
    fn dropping_seeds_removes_the_guests_writes_and_puts_back_nothing_of_the_callers_folder() {
        let s = scratch();
        // The caller's own build folder, hidden from the guest.
        put(&s.source, "target/secret.txt", "the caller's\n");
        let outside = s.base.parent().unwrap().join("outside");
        put(&outside, "cache/keep.txt", "outside\n");
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        let upper = workspace.root().to_path_buf();
        // The guest emptied the seed and wrote over it, as `cargo clean` and a build do.
        guest_dir(&upper, "target", true);
        guest_file(&upper, "target/debug/app", "built\n", 0o100_755);
        // A seed under folders made only to hold it.
        guest_dir(&upper, "made/for", false);
        guest_file(&upper, "made/for/cache/x", "x\n", 0o100_644);
        // A link the guest made where a seed's folder was: the seed is not followed out.
        std::os::unix::fs::symlink(&outside, upper.join("link")).unwrap();
        guest_file(&upper, "kept.txt", "a real change\n", 0o100_644);

        let seeds = ["target", "made/for/cache", "link/cache"].map(String::from);
        workspace.drop_seeds(&seeds).unwrap();

        assert!(lstat(&upper.join("target")).unwrap().is_none());
        assert!(lstat(&upper.join("made")).unwrap().is_none());
        assert_eq!(
            fs::read_to_string(outside.join("cache/keep.txt")).unwrap(),
            "outside\n"
        );
        let set = workspace.list().unwrap().changeset;
        let all: Vec<String> = set.paths().map(|p| p.display().to_string()).collect();
        assert!(all.iter().all(|p| !p.starts_with("target")), "{all:?}");
        assert!(all.contains(&"kept.txt".to_string()), "{all:?}");
        assert_eq!(
            fs::read_to_string(s.source.join("target/secret.txt")).unwrap(),
            "the caller's\n"
        );
    }

    #[test]
    fn a_discard_puts_the_projects_version_back_and_a_bulk_discard_skips_a_conflict() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let one = Changeset {
            deleted: vec![
                Change::new("old.txt", Kind::File),
                Change::new("redo/y.txt", Kind::File),
            ],
            ..Changeset::default()
        };
        let discarded = workspace.discard(&one, Conflicts::Take).unwrap();
        assert_eq!(
            names(&discarded.discarded.deleted),
            ["old.txt", "redo/y.txt"]
        );
        let set = workspace.list().unwrap().changeset;
        assert!(!names(&set.deleted).contains(&"old.txt".to_string()));
        assert!(!names(&set.deleted).contains(&"redo/y.txt".to_string()));
        assert_eq!(
            fs::read_to_string(workspace.root().join("redo/y.txt")).unwrap(),
            "y\n"
        );

        put(&s.source, "src/main.rs", "the user's edit\n");
        let all = workspace.list().unwrap().changeset;
        let discarded = workspace.discard(&all, Conflicts::Skip).unwrap();
        assert_eq!(discarded.skipped, [PathBuf::from("src/main.rs")]);
        assert_eq!(
            names(&workspace.list().unwrap().changeset.changed),
            ["src/main.rs"]
        );
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "the user's edit\n"
        );
    }

    #[test]
    fn a_hold_and_a_session_on_a_kept_layer_refuse_each_other() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let id = workspace.keep().unwrap();
        drop(workspace);
        let store = LayerKept::new(&s.kept);
        let reader = store.open(&id).unwrap();
        let hold = reader.hold().unwrap();
        let busy = store.open_for_session(&id).err().unwrap().code();
        assert_eq!(busy, ampoule_sandbox::ErrorCode::KeptCopyBusy);
        drop(hold);
        let session = store.open_for_session(&id).unwrap();
        let busy = reader.hold().err().unwrap().code();
        assert_eq!(busy, ampoule_sandbox::ErrorCode::KeptCopyBusy);
        drop(session);
        drop(reader.hold().unwrap());
    }

    #[test]
    fn a_new_child_after_review_stops_every_mutation() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        put(workspace.root(), "docs/first", "a");
        let id = workspace.keep().unwrap();
        drop(workspace);
        let store = LayerKept::new(&s.kept);
        let pending = store.open(&id).unwrap().list().unwrap();
        let mut reviewed = store.open_reviewed(&id, pending.clone()).unwrap();
        put(reviewed.root(), "docs/second", "b");
        assert!(matches!(
            reviewed.apply(&pending),
            Err(Error::ChangeMoved { .. })
        ));
        assert!(matches!(
            reviewed.discard(&pending.changeset, Conflicts::Take),
            Err(Error::ChangeMoved { .. })
        ));
        // Model a descriptor duplicated while the lease was held. On Unix a
        // close alone can leave the lock held until the last duplicate closes.
        let lease = take_lease(&store.home(&id).unwrap()).unwrap().unwrap();
        let duplicate = lease.0.try_clone().unwrap();
        let busy = store.delete_reviewed(&id, &pending);
        assert!(matches!(busy, Err(Error::KeptCopyBusy { .. })), "{busy:?}");
        drop(lease);
        let stale = store.delete_reviewed(&id, &pending);
        assert!(matches!(stale, Err(Error::ChangeMoved { .. })), "{stale:?}");
        drop(duplicate);
        assert!(!s.source.join("docs").exists());
        assert!(reviewed.root().join("docs/first").is_file());
        assert!(reviewed.root().join("docs/second").is_file());
    }

    #[test]
    fn a_kept_layer_is_listed_opened_held_by_one_session_and_deleted() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let id = workspace.keep().unwrap();
        drop(workspace);
        let store = LayerKept::new(&s.kept);
        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].source, s.source);
        let held = store.open_for_session(&id).unwrap();
        assert_eq!(
            names(&held.list().unwrap().changeset.added),
            ["new", "new/n.txt"]
        );
        let busy = store.open_for_session(&id).err().unwrap().code();
        assert_eq!(busy, ampoule_sandbox::ErrorCode::KeptCopyBusy);
        let mut alone = store.open(&id).unwrap();
        let refused = alone
            .discard(&Changeset::default(), Conflicts::Take)
            .err()
            .unwrap()
            .code();
        assert_eq!(refused, ampoule_sandbox::ErrorCode::KeptCopyBusy);
        assert_eq!(
            store.delete(&id).err().unwrap().code(),
            ampoule_sandbox::ErrorCode::KeptCopyBusy
        );
        drop(held);
        store.delete(&id).unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    /// Regression: listing read the state of every folder in the store, such as the 2 GB state of
    /// a disk copy, and each start of a world listed the store twice. A folder with no layer is
    /// not a kept layer, whatever its state holds, and is not read.
    #[test]
    fn a_folder_without_a_layer_is_not_a_kept_layer() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        let id = workspace.keep().unwrap();
        drop(workspace);
        let other = "0123456789abcdef0123456789abcdef";
        fs::create_dir_all(s.kept.join(other)).unwrap();
        fs::copy(
            s.kept.join(id.as_str()).join(STATE),
            s.kept.join(other).join(STATE),
        )
        .unwrap();
        let store = LayerKept::new(&s.kept);
        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        let other = KeptId::parse(other).unwrap();
        assert_eq!(
            store.info(&other).err().unwrap().code(),
            ampoule_sandbox::ErrorCode::KeptCopyUnknown
        );
    }

    #[test]
    fn a_change_made_in_one_session_is_a_conflict_when_the_project_changes_it_before_the_next() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(workspace.root(), "README.md", "agent\n", 0o100_644);
        let id = workspace.keep().unwrap();
        drop(workspace);
        std::thread::sleep(std::time::Duration::from_millis(20));
        put(&s.source, "README.md", "the user's edit between sessions\n");
        let store = LayerKept::new(&s.kept);
        let mut next = store.open_for_session(&id).unwrap();
        let pending = next.list().unwrap();
        let applied = next.apply(&pending).unwrap();
        assert_eq!(
            applied.refused.len(),
            1,
            "the edit came after the agent's change"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_replaced_ignore_file_cannot_redirect_the_snapshot_read() {
        let s = scratch();
        put(&s.source, ".gitignore", "first\n");
        let entries = crate::snapshot::ignore_entries(&s.source).unwrap();
        let path = s.source.join(".gitignore");
        fs::remove_file(&path).unwrap();
        put(&s.source, "other", "second\n");
        std::os::unix::fs::symlink("other", path).unwrap();
        assert!(crate::ignore_files(&s.source, &entries).is_err());
        assert!(crate::snapshot::ignore_entries(&s.source)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn older_kept_layers_cannot_hide_changes_under_new_host_rules() {
        let s = scratch();
        let mut copy = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        let id = copy.keep().unwrap();
        drop(copy);
        let store = LayerKept::new(&s.kept);
        let path = store.home(&id).unwrap().join(STATE);
        let mut saved: Json = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        saved.as_object_mut().unwrap().remove("ignore_files");
        fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        put(&s.source, ".gitignore", "*\n");
        assert!(store.open(&id).unwrap().ignore_files().unwrap().is_empty());
        saved["ignore_files"] = json!(false);
        fs::write(path, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(store.open(&id).is_err());
    }

    #[test]
    fn a_kept_layer_uses_the_initial_ignore_files_even_after_reopening() {
        let s = scratch();
        put(&s.source, ".gitignore", "before\n");
        let mut copy = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(copy.root(), "src/change", "x", 0o100_644);
        put(&s.source, ".gitignore", "between\n");
        let id = copy.keep().unwrap();
        drop(copy);
        put(&s.source, "src/.gitignore", "change\n");
        fs::remove_file(s.source.join(".gitignore")).unwrap();
        let reopened = LayerKept::new(&s.kept).open(&id).unwrap();
        assert_eq!(
            reopened.ignore_files().unwrap(),
            vec![IgnoreFile {
                dir: PathBuf::new(),
                text: "before\n".into(),
            }]
        );
    }

    #[test]
    fn the_ignore_files_are_those_above_a_change_read_from_the_project() {
        let s = scratch();
        put(&s.source, ".git/info/exclude", "*.tmp\n");
        put(&s.source, ".gitignore", "target/\n");
        put(&s.source, "src/.gitignore", "gen/\n");
        put(&s.source, "web/.gitignore", "dist/\n");
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(workspace.root(), "src/gen/a.rs", "", 0o100_644);
        guest_file(workspace.root(), ".gitignore", "*\n", 0o100_644);
        let files: Vec<(String, String)> = workspace
            .ignore_files()
            .unwrap()
            .into_iter()
            .map(|f| (f.dir.to_string_lossy().into_owned(), f.text))
            .collect();
        assert_eq!(
            files,
            [
                (String::new(), "*.tmp\n".to_string()),
                (String::new(), "target/\n".to_string()),
                ("src".to_string(), "gen/\n".to_string()),
            ]
        );
    }

    #[test]
    fn checkpoints_save_list_and_rewind_bash_writes() {
        let s = scratch();
        put(&s.source, "app.txt", "hello");
        put(&s.source, "keep.txt", "stay");
        let mut copy = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();

        // Invalid checkpoint names are refused cleanly.
        for bad in ["", ".", "..", "../escape", "a/b", "with space"] {
            assert_eq!(
                copy.checkpoint(bad).unwrap_err().code(),
                ampoule_sandbox::ErrorCode::CheckpointInvalid
            );
            assert_eq!(
                copy.rewind(bad).unwrap_err().code(),
                ampoule_sandbox::ErrorCode::CheckpointInvalid
            );
        }
        assert_eq!(
            copy.rewind("missing").unwrap_err().code(),
            ampoule_sandbox::ErrorCode::CheckpointUnknown
        );

        // Save initial clean checkpoint, then simulate bash writes (modify same-size file, add
        // nested file and symlink, delete existing file via whiteout).
        let clean = copy.checkpoint("clean").unwrap();
        assert_eq!(clean.name, "clean");
        assert_eq!(clean.pending, 0);

        guest_file(copy.root(), "app.txt", "v1111", 0o100_644);
        guest_file(copy.root(), "nested/added.txt", "step1", 0o100_644);
        let step1 = copy.checkpoint("step1").unwrap();
        assert_eq!(step1.pending, 3); // nested/, nested/added.txt, app.txt

        // Further destructive bash writes after step1: same-size edit, extra file, whiteout delete.
        guest_file(copy.root(), "app.txt", "v2222", 0o100_644);
        guest_file(copy.root(), "trash.tmp", "boom", 0o100_644);
        #[cfg(unix)]
        {
            ampoule_upper::write_whiteout(&copy.root().join("keep.txt")).unwrap();
            sys::symlink(Path::new("app.txt"), &copy.root().join("link.txt")).unwrap();
        }
        assert!(copy.changes().unwrap().len() >= 5);

        let listed = copy.checkpoints().unwrap();
        let names: Vec<&str> = listed.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["clean", "step1"]);

        // Rewind to step1: app.txt returns to "v1111", nested/added.txt remains, trash/whiteout/link gone.
        let rewound = copy.rewind("step1").unwrap();
        assert_eq!(rewound.name, "step1");
        assert_eq!(rewound.pending, 3);
        assert_eq!(
            fs::read_to_string(copy.root().join("app.txt")).unwrap(),
            "v1111"
        );
        assert_eq!(
            fs::read_to_string(copy.root().join("nested/added.txt")).unwrap(),
            "step1"
        );
        assert!(!copy.root().join("trash.tmp").exists());
        assert!(!copy.root().join("keep.txt").exists());
        assert!(!copy.root().join("link.txt").exists());
        assert!(copy.changes().unwrap().deleted.is_empty());

        // Keep the copy, reopen from store, and verify checkpoints survive persistence and can be
        // rewound repeatedly (to clean, then back to step1!).
        let id = copy.keep().unwrap();
        drop(copy);

        let store = LayerKept::new(&s.kept);
        let mut reopened = store.open(&id).unwrap();
        assert_eq!(reopened.checkpoints().unwrap().len(), 2);

        let rewound_clean = reopened.rewind("clean").unwrap();
        assert_eq!(rewound_clean.pending, 0);
        assert!(reopened.changes().unwrap().is_empty());

        let rewound_again = reopened.rewind("step1").unwrap();
        assert_eq!(rewound_again.pending, 3);
        assert_eq!(
            fs::read_to_string(reopened.root().join("app.txt")).unwrap(),
            "v1111"
        );

        // An active session lease blocks outside checkpoint/rewind with KeptCopyBusy.
        let _active = store.open_for_session(&id).unwrap();
        assert_eq!(
            reopened.checkpoint("blocked").unwrap_err().code(),
            ampoule_sandbox::ErrorCode::KeptCopyBusy
        );
        assert_eq!(
            reopened.rewind("clean").unwrap_err().code(),
            ampoule_sandbox::ErrorCode::KeptCopyBusy
        );
    }
}

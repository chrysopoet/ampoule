//! The workspace adapter of poet-sandbox: a [`Cloner`] that copies a folder on this machine, cloning
//! (copy-on-write) where the file system can and copying where it cannot, a [`Workspace`] that reads
//! what changed from the files' change times and applies and discards it,
//! and [`DiskKept`], the store of kept copies. It holds no rule of its own:
//! what changed and whether it may be applied are decided by `poet-sandbox`.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

mod copy;
mod git;
mod layer;
mod snapshot;
mod state;
mod sys;
mod write;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use poet_sandbox::{
    Applied, Change, Changeset, Cloner, Conflicts, Discarded, Entry, Error, IgnoreFile, KeptCopies,
    KeptId, KeptInfo, Kind, Pending, Refusal, Snapshot, Workspace,
};
use state::{Journal, State, LOCK, ROOT, SESSION};
use tempfile::TempDir;

pub use layer::{LayerCloner, LayerKept, LayerWorkspace};

/// How a folder is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    /// Clone where this system can (APFS on macOS, reflink on Linux file systems that have it), and
    /// copy each file the system cannot clone.
    Clone,
    /// Always copy the bytes.
    Copy,
}

/// A [`Cloner`] that puts each workspace in a folder of its own under `base`. To be cloned and not
/// copied, `base` has to be on the same file system as the folder that is cloned.
#[derive(Debug, Clone)]
pub struct DiskCloner {
    base: PathBuf,
    strategy: Strategy,
    kept: Option<PathBuf>,
}

impl DiskCloner {
    /// A cloner that clones where it can. `base` is made if it is not there.
    pub fn new(base: impl Into<PathBuf>) -> DiskCloner {
        DiskCloner {
            base: base.into(),
            strategy: Strategy::Clone,
            kept: None,
        }
    }

    /// A cloner with the strategy `strategy`.
    pub fn with_strategy(base: impl Into<PathBuf>, strategy: Strategy) -> DiskCloner {
        DiskCloner {
            base: base.into(),
            strategy,
            kept: None,
        }
    }

    /// This cloner, whose workspaces are kept in `kept`, the folder of a [`DiskKept`], when
    /// [`Workspace::keep`] is called. `kept` has to be on the same file system as `base`.
    /// Without it, keeping a workspace fails.
    pub fn with_kept(mut self, kept: impl Into<PathBuf>) -> DiskCloner {
        self.kept = Some(kept.into());
        self
    }
}

impl Cloner for DiskCloner {
    fn clone_workspace(&self, source: &Path) -> Result<Box<dyn Workspace>, Error> {
        make(self, source).map(|workspace| Box::new(workspace) as Box<dyn Workspace>)
    }
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn make(cloner: &DiskCloner, source: &Path) -> Result<DiskWorkspace, Error> {
    let failed = Error::WorkspaceCloneFailed;
    if !source.is_dir() {
        return Err(failed(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} is not a folder", source.display()),
        )));
    }
    fs::create_dir_all(&cloner.base).map_err(failed)?;
    let dir = TempDir::with_prefix_in("workspace-", &cloner.base).map_err(failed)?;
    let root = dir.path().join(ROOT);
    let state = start(source, &root, cloner.strategy, dir.path()).map_err(failed)?;
    Ok(DiskWorkspace {
        root,
        ignore: state.ignore_files.clone(),
        place: Place::Temp {
            dir: Some(dir),
            state,
        },
        kept: cloner.kept.clone(),
    })
}

/// Copies `source` to `root` and records the starting point of both. `home` is the copy's own
/// folder, which the clock is waited on in.
fn start(source: &Path, root: &Path, strategy: Strategy, home: &Path) -> io::Result<State> {
    copy::copy_tree(source, root, strategy)?;
    let source_before = snapshot::take(source)?;
    let copy_before = snapshot::take(root)?;
    // A change after this point gets a later change time than every file recorded above, on a file
    // system whose clock is coarse too.
    snapshot::wait_for_next_tick(home)?;
    let ignore_files = ignore_files(root, &copy_before)?;
    Ok(State {
        source: source.to_path_buf(),
        source_before,
        copy_before,
        ignore_files,
        base: git::head_of(source),
        ..State::default()
    })
}

/// The project's ignore files in the copy just made, which is the project as it was:
/// `.git/info/exclude` first, then every `.gitignore` found in `snapshot`, in path order.
fn ignore_files(root: &Path, snapshot: &Snapshot) -> io::Result<Vec<IgnoreFile>> {
    let read = |path: &Path| -> io::Result<String> {
        use std::io::Read;
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // A link or pipe may have replaced a rule file since the walk.
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut file = options.open(root.join(path))?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("ignore file changed kind during snapshot"));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let mut files = vec![];
    let exclude = Path::new(".git/info/exclude");
    if snapshot
        .get(exclude)
        .is_some_and(|entry| entry.kind == Kind::File)
    {
        files.push(IgnoreFile {
            dir: PathBuf::new(),
            text: read(exclude)?,
        });
    }
    for (path, entry) in snapshot.iter() {
        if entry.kind == Kind::File && path.file_name() == Some(".gitignore".as_ref()) {
            files.push(IgnoreFile {
                dir: path.parent().map(Path::to_path_buf).unwrap_or_default(),
                text: read(path)?,
            });
        }
    }
    Ok(files)
}

/// Where a workspace lives: a temporary folder removed when it is dropped, or a kept copy's folder,
/// which stays.
#[derive(Debug)]
enum Place {
    Temp {
        dir: Option<TempDir>,
        state: State,
    },
    Kept {
        dir: PathBuf,
        id: KeptId,
        /// The session lease, held while a sandbox session uses this workspace.
        session: Option<File>,
    },
}

/// A copy of a folder, made by [`DiskCloner`] or opened from [`DiskKept`]. Dropping one that is not
/// kept removes the copy.
#[derive(Debug)]
pub struct DiskWorkspace {
    root: PathBuf,
    place: Place,
    /// The ignore files when the copy was made.
    ignore: Vec<IgnoreFile>,
    /// Where [`Workspace::keep`] moves the copy.
    kept: Option<PathBuf>,
}

/// Holds a lock on a file until dropped.
struct Locked(File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Locks `dir`'s lock file, waiting for whoever holds it.
fn lock(dir: &Path) -> io::Result<Locked> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))?;
    file.lock()?;
    Ok(Locked(file))
}

/// Reads a kept copy's state, finishing an apply that a crash interrupted: the commit is
/// run again, which skips what was done, and the starting points move as the apply would have
/// moved them. The caller holds the lock.
fn load(dir: &Path) -> io::Result<State> {
    let mut state = State::load(dir)?;
    if let Some(journal) = Journal::load(dir)? {
        let root = dir.join(ROOT);
        write::commit(&journal.changes, &root, &state.source)?;
        let source = state.source.clone();
        move_starting_points(&mut state, &journal.changes, &journal.seen, &source)?;
        state.save(dir)?;
        Journal::clear(dir)?;
    }
    Ok(state)
}

/// After `changes` were written from the copy to `to`, each path's starting point is what was
/// written on the copy's side and what is there now on the other.
fn move_starting_points(
    state: &mut State,
    changes: &Changeset,
    seen: &BTreeMap<PathBuf, Option<Entry>>,
    to: &Path,
) -> io::Result<()> {
    for path in changes.paths() {
        state
            .copy_before
            .set(path, seen.get(path).copied().flatten());
        state.source_before.set(path, snapshot::entry_at(to, path)?);
    }
    Ok(())
}

/// Whether two optional entries are the same for a changeset.
fn same(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_as(b),
        _ => false,
    }
}

impl DiskWorkspace {
    fn export_patch(&self, changes: &Changeset) -> Result<String, Error> {
        let base = self.base()?;
        let root = self.root.clone();
        git::patch(
            &self.root,
            &self.root.join(".git").join("objects"),
            &base,
            changes,
            &|path| executable(&root.join(path)),
        )
    }

    /// The copy's own folder, beside its files: where the clock is waited on.
    fn home(&self) -> PathBuf {
        self.root
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    /// The session lease of a kept copy, taken for a write into it: refused with
    /// [`Error::KeptCopyBusy`] while a sandbox session holds it. A temporary copy has none.
    fn lease(&self) -> Result<Option<File>, Error> {
        match &self.place {
            Place::Temp { .. } => Ok(None),
            Place::Kept { dir, id, .. } => DiskKept::take_lease(dir)?
                .map(Some)
                .ok_or_else(|| Error::KeptCopyBusy { id: id.to_string() }),
        }
    }

    /// The base commit the copy was made from, for a patch. A copy made from a folder
    /// that is not a git repository with a commit has none.
    fn base(&self) -> Result<String, Error> {
        let state = self.read_state()?;
        match state.base {
            Some(base) if self.root.join(".git").exists() => Ok(base),
            _ => Err(Error::NotARepository),
        }
    }

    /// The state as it is now: a kept copy's is read under its lock, a temporary one's is in
    /// memory.
    fn read_state(&self) -> Result<State, Error> {
        match &self.place {
            Place::Temp { state, .. } => Ok(state.clone()),
            Place::Kept { dir, .. } => {
                let _lock = lock(dir).map_err(Error::WorkspaceFailed)?;
                load(dir).map_err(Error::WorkspaceFailed)
            }
        }
    }

    /// Runs `work` on the state, under the kept copy's lock, and writes the state back after.
    fn with_state<T>(
        &mut self,
        work: impl FnOnce(&mut State, &Path, Option<&Path>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let root = self.root.clone();
        let home = self.home();
        let result = match &mut self.place {
            Place::Temp { state, .. } => work(state, &root, None),
            Place::Kept { dir, .. } => {
                let dir = dir.clone();
                let _lock = lock(&dir).map_err(Error::WorkspaceFailed)?;
                let mut state = load(&dir).map_err(Error::WorkspaceFailed)?;
                let result = work(&mut state, &root, Some(&dir))?;
                state.save(&dir).map_err(Error::WorkspaceFailed)?;
                Journal::clear(&dir).map_err(Error::WorkspaceFailed)?;
                Ok(result)
            }
        }?;
        // A change after this gets a later change time than every starting point just recorded.
        snapshot::wait_for_next_tick(&home).map_err(Error::WorkspaceFailed)?;
        Ok(result)
    }
}

/// Writes `changes` from `root` to `state.source`, as they were seen, each path on its own: a path
/// that is no longer as it was seen is not written, and is returned as refused. The
/// others are staged, checked again, noted in the journal of a kept copy, committed, and their
/// starting points moved.
fn write_out(
    state: &mut State,
    root: &Path,
    journal_dir: Option<&Path>,
    changes: &Changeset,
    seen: &BTreeMap<PathBuf, Option<Entry>>,
) -> Result<Vec<Refusal>, Error> {
    let failed = Error::WorkspaceFailed;
    let to = state.source.clone();
    write::stage(changes, root, &to).map_err(failed)?;
    let mut refused = Vec::new();
    let mut moved = Vec::new();
    for path in changes.paths() {
        let now = snapshot::entry_at(root, path).map_err(failed)?;
        if !same(now.as_ref(), seen.get(path).and_then(Option::as_ref)) {
            write::unstage(&only_paths(changes, &[path.to_path_buf()]), &to);
            moved.push(path.to_path_buf());
            refused.push(Refusal {
                path: path.to_path_buf(),
                error: Error::ChangeMoved {
                    path: path.to_path_buf(),
                },
            });
        }
    }
    moved.sort();
    let ready = without(changes, &moved);
    let ready_seen: BTreeMap<PathBuf, Option<Entry>> = seen
        .iter()
        .filter(|(path, _)| moved.binary_search(path).is_err())
        .map(|(path, entry)| (path.clone(), *entry))
        .collect();
    if let Some(dir) = journal_dir {
        let journal = Journal {
            changes: ready.clone(),
            seen: ready_seen.clone(),
        };
        if let Err(error) = journal.save(dir) {
            write::unstage(&ready, &to);
            return Err(failed(error));
        }
    }
    write::commit(&ready, root, &to).map_err(failed)?;
    move_starting_points(state, &ready, &ready_seen, &to).map_err(failed)?;
    Ok(refused)
}

/// `set` without the changes of `paths`, which are sorted.
fn without(set: &Changeset, paths: &[PathBuf]) -> Changeset {
    let keep = |list: &[Change]| -> Vec<Change> {
        list.iter()
            .filter(|change| paths.binary_search(&change.path).is_err())
            .cloned()
            .collect()
    };
    Changeset {
        added: keep(&set.added),
        changed: keep(&set.changed),
        deleted: keep(&set.deleted),
    }
}

/// Each path of `changes` with its entry in `now`.
fn seen_in(changes: &Changeset, now: &Snapshot) -> BTreeMap<PathBuf, Option<Entry>> {
    changes
        .paths()
        .map(|path| (path.to_path_buf(), now.get(path).copied()))
        .collect()
}

/// The changes of `set` whose paths are in `paths`.
fn only_paths(set: &Changeset, paths: &[PathBuf]) -> Changeset {
    let keep = |list: &[Change]| -> Vec<Change> {
        list.iter()
            .filter(|change| paths.binary_search(&change.path).is_ok())
            .cloned()
            .collect()
    };
    Changeset {
        added: keep(&set.added),
        changed: keep(&set.changed),
        deleted: keep(&set.deleted),
    }
}

/// Makes `paths` of the copy what the source holds now, and moves their starting points.
fn take_from_source(state: &mut State, root: &Path, paths: &[PathBuf]) -> Result<(), Error> {
    let failed = Error::WorkspaceFailed;
    write::mirror(paths, &state.source, root).map_err(failed)?;
    for path in paths {
        state
            .copy_before
            .set(path, snapshot::entry_at(root, path).map_err(failed)?);
        state.source_before.set(
            path,
            snapshot::entry_at(&state.source, path).map_err(failed)?,
        );
    }
    Ok(())
}

impl Workspace for DiskWorkspace {
    fn root(&self) -> &Path {
        &self.root
    }

    fn list(&self) -> Result<Pending, Error> {
        let state = self.read_state()?;
        let now = snapshot::take(&self.root).map_err(Error::WorkspaceFailed)?;
        let changeset = Changeset::between(&state.copy_before, &now);
        let seen = seen_in(&changeset, &now);
        Ok(Pending { changeset, seen })
    }

    fn apply(&mut self, pending: &Pending) -> Result<Applied, Error> {
        self.with_state(|state, root, dir| {
            let failed = Error::WorkspaceFailed;
            let now = snapshot::take(root).map_err(failed)?;
            let listed = Changeset::between(&state.copy_before, &now).only(&pending.changeset);
            let current = snapshot::take(&state.source).map_err(failed)?;
            let (applicable, mut refused) = listed.split_applicable(&state.source_before, &current);
            let mut moved: Vec<PathBuf> = applicable
                .paths()
                .filter(|path| {
                    !pending.seen.contains_key(*path)
                        || !same(
                            now.get(path),
                            pending.seen.get(*path).and_then(Option::as_ref),
                        )
                })
                .map(Path::to_path_buf)
                .collect();
            moved.sort();
            refused.extend(moved.iter().map(|path| Refusal {
                path: path.clone(),
                error: Error::ChangeMoved { path: path.clone() },
            }));
            let ready = without(&applicable, &moved);
            let seen = seen_in(&ready, &now);
            refused.extend(write_out(state, root, dir, &ready, &seen)?);
            refused.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(Applied {
                written: ready,
                refused,
            })
        })
    }

    fn discard(&mut self, changes: &Changeset, conflicts: Conflicts) -> Result<Discarded, Error> {
        // The copy is written, so no session may open on it while this runs.
        let _lease = self.lease()?;
        self.with_state(|state, root, _| {
            let failed = Error::WorkspaceFailed;
            let now = snapshot::take(root).map_err(failed)?;
            let copy_changes = Changeset::between(&state.copy_before, &now);
            let wanted: Vec<&Path> = changes.paths().collect();
            let mut paths: Vec<PathBuf> = copy_changes
                .paths()
                .filter(|path| wanted.iter().any(|w| path.starts_with(w)))
                .map(Path::to_path_buf)
                .collect();
            paths.sort();
            let source_now = snapshot::take(&state.source).map_err(failed)?;
            let source_changes = Changeset::between(&state.source_before, &source_now);
            let on_source: std::collections::BTreeSet<&Path> = source_changes.paths().collect();
            let (taken, skipped): (Vec<PathBuf>, Vec<PathBuf>) = match conflicts {
                Conflicts::Take => (paths, Vec::new()),
                Conflicts::Skip => paths
                    .into_iter()
                    .partition(|path| !on_source.contains(path.as_path())),
            };
            take_from_source(state, root, &taken)?;
            Ok(Discarded {
                discarded: only_paths(&copy_changes, &taken),
                skipped,
            })
        })
    }

    fn patch(&self) -> Result<String, Error> {
        self.export_patch(&self.changes()?)
    }

    fn patch_only(&self, wanted: &Changeset) -> Result<String, Error> {
        self.export_patch(&self.changes()?.only(wanted))
    }

    fn branch(&self, name: &str) -> Result<String, Error> {
        let state = self.read_state()?;
        let base = state.base.clone().ok_or(Error::NotARepository)?;
        if !state.source.join(".git").exists() {
            return Err(Error::NotARepository);
        }
        let changes = self.list()?.changeset;
        let root = self.root.clone();
        git::branch(
            &self.root,
            &self.root.join(".git").join("objects"),
            &base,
            &changes,
            &state.source,
            name,
            &|path| executable(&root.join(path)),
        )
    }

    fn end_session(&mut self) {
        if let Place::Kept { session, .. } = &mut self.place {
            *session = None;
        }
    }

    fn ignore_files(&self) -> Result<Vec<IgnoreFile>, Error> {
        Ok(self.ignore.clone())
    }

    fn keep(&mut self) -> Result<KeptId, Error> {
        let failed = Error::WorkspaceFailed;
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
            .ok_or_else(|| failed(io::Error::other("the copy is gone")))?;
        let from = temp.keep();
        if let Err(error) = fs::rename(&from, &target) {
            // Put it back where it was, so dropping the workspace still removes it.
            *dir = TempDir::with_prefix_in("gone-", from.parent().unwrap_or(&from)).ok();
            let _ = remove_dir_all(&from);
            return Err(failed(error));
        }
        state.made = now_seconds();
        state.save(&target).map_err(failed)?;
        self.root = target.join(ROOT);
        self.place = Place::Kept {
            dir: target,
            id: id.clone(),
            session: None,
        };
        Ok(id)
    }

    fn delete(self: Box<Self>) -> Result<(), Error> {
        match self.place {
            Place::Temp { dir: Some(dir), .. } => {
                close_temp_dir(dir).map_err(Error::WorkspaceFailed)
            }
            Place::Temp { dir: None, .. } | Place::Kept { .. } => Ok(()),
        }
    }
}

/// Removes `path` recursively, relaxing read-only directory modes (such as Go's `0555` module
/// cache folders) when the first pass hits `PermissionDenied`.
pub(crate) fn remove_dir_all(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            make_tree_writable(path);
            fs::remove_dir_all(path)
        }
        Err(error) => Err(error),
    }
}

/// Removes a `TempDir` via [`remove_dir_all`] so read-only folders written by a guest do not block
/// workspace cleanup.
pub(crate) fn close_temp_dir(dir: TempDir) -> io::Result<()> {
    let path = dir.keep();
    remove_dir_all(&path)
}

#[cfg(unix)]
fn make_tree_writable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        let mode = meta.permissions().mode();
        if mode & 0o700 != 0o700 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o700));
        }
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                make_tree_writable(&entry.path());
            }
        }
    }
}

#[cfg(not(unix))]
fn make_tree_writable(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let mut perms = meta.permissions();
    if perms.readonly() {
        perms.set_readonly(false);
        let _ = fs::set_permissions(path, perms);
    }
    if meta.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                make_tree_writable(&entry.path());
            }
        }
    }
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o100 != 0)
}

#[cfg(not(unix))]
fn executable(_path: &Path) -> bool {
    false
}

/// The store of kept copies in one folder: each copy is `<id>/root`, beside its state,
/// its lock and its session lease.
#[derive(Debug, Clone)]
pub struct DiskKept {
    base: PathBuf,
}

impl DiskKept {
    /// The store in `base`, which is made when a copy is first kept.
    pub fn new(base: impl Into<PathBuf>) -> DiskKept {
        DiskKept { base: base.into() }
    }

    /// The folder of the kept copy `id`, which must be there.
    fn dir(&self, id: &KeptId) -> Result<PathBuf, Error> {
        let dir = self.base.join(id.as_str());
        if dir.join(ROOT).is_dir() {
            Ok(dir)
        } else {
            Err(Error::KeptCopyUnknown { id: id.to_string() })
        }
    }

    fn workspace(&self, id: &KeptId, session: Option<File>) -> Result<DiskWorkspace, Error> {
        let dir = self.dir(id)?;
        let state = {
            let _lock = lock(&dir).map_err(Error::WorkspaceFailed)?;
            load(&dir).map_err(Error::WorkspaceFailed)?
        };
        Ok(DiskWorkspace {
            root: dir.join(ROOT),
            ignore: state.ignore_files,
            place: Place::Kept {
                dir,
                id: id.clone(),
                session,
            },
            kept: Some(self.base.clone()),
        })
    }

    /// The session lease of `dir`, taken without waiting; `None` when a session holds it.
    fn take_lease(dir: &Path) -> Result<Option<File>, Error> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(SESSION))
            .map_err(Error::WorkspaceFailed)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(Error::WorkspaceFailed(error)),
        }
    }
}

impl KeptCopies for DiskKept {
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
        let dir = self.dir(id)?;
        // A folder still being made has no state yet, and is not a kept copy.
        let state = State::load(&dir).map_err(|_| unknown())?;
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
        let dir = self.dir(id)?;
        let Some(mut lease) = DiskKept::take_lease(&dir)? else {
            return Err(Error::KeptCopyBusy { id: id.to_string() });
        };
        // The lease names who holds it, for a person who looks; the lock is what counts.
        use std::io::Write;
        let _ = lease.set_len(0);
        let _ = writeln!(lease, "{} {}", std::process::id(), now_seconds());
        Ok(Box::new(self.workspace(id, Some(lease))?))
    }

    fn delete(&self, id: &KeptId) -> Result<(), Error> {
        let dir = self.dir(id)?;
        let busy = || Error::KeptCopyBusy { id: id.to_string() };
        let lock = lock(&dir).map_err(Error::WorkspaceFailed)?;
        let Some(lease) = DiskKept::take_lease(&dir)? else {
            return Err(busy());
        };
        drop(lease);
        // The folder goes first under another name, so a reader never finds half a copy.
        let gone = self.base.join(format!(".deleting-{id}"));
        fs::rename(&dir, &gone).map_err(Error::WorkspaceFailed)?;
        // The lock file is in the folder, and Windows does not remove a folder with an open file
        // in it, so the lock is released before the folder is removed. Nothing else can
        // reach the copy by its id once it is renamed.
        drop(lock);
        remove_dir_all(&gone).map_err(Error::WorkspaceFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An apply stopped after its journal and part of its commit, as by a crash, is finished when
    /// the kept copy is next opened: every listed path reaches the source, and none is listed again
    ///.
    #[test]
    fn an_apply_cut_short_after_its_journal_is_finished_at_the_next_open() {
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("source");
        fs::create_dir_all(source.join("src")).unwrap();
        fs::write(source.join("src/main.rs"), "before").unwrap();
        fs::write(source.join("old.txt"), "old").unwrap();
        let kept_base = scratch.path().join("kept");
        let cloner = DiskCloner::new(scratch.path().join("copies")).with_kept(&kept_base);
        let mut workspace = cloner.clone_workspace(&source).unwrap();
        let root = workspace.root().to_path_buf();
        fs::write(root.join("src/main.rs"), "after").unwrap();
        fs::create_dir_all(root.join("new/deep")).unwrap();
        fs::write(root.join("new/deep/f.txt"), "new").unwrap();
        fs::remove_file(root.join("old.txt")).unwrap();
        let id = workspace.keep().unwrap();
        drop(workspace);

        // The first half of an apply, as `write_out` does it, then a crash: one file renamed in,
        // nothing else committed, the state not moved.
        let dir = kept_base.join(id.as_str());
        let root = dir.join(ROOT);
        let state = State::load(&dir).unwrap();
        let now = snapshot::take(&root).unwrap();
        let changes = Changeset::between(&state.copy_before, &now);
        let seen = seen_in(&changes, &now);
        write::stage(&changes, &root, &source).unwrap();
        Journal {
            changes: changes.clone(),
            seen,
        }
        .save(&dir)
        .unwrap();
        fs::rename(
            write::beside(&source, Path::new("src/main.rs")),
            source.join("src/main.rs"),
        )
        .unwrap();

        let store = DiskKept::new(&kept_base);
        let reopened = store.open(&id).unwrap();
        assert!(
            reopened.list().unwrap().changeset.is_empty(),
            "listed again"
        );
        assert_eq!(
            fs::read_to_string(source.join("src/main.rs")).unwrap(),
            "after"
        );
        assert_eq!(
            fs::read_to_string(source.join("new/deep/f.txt")).unwrap(),
            "new"
        );
        assert!(!source.join("old.txt").exists());
        assert!(Journal::load(&dir).unwrap().is_none());
        let staged_left = fs::read_dir(source.join("new/deep"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".poet-sandbox-tmp")
            });
        assert!(!staged_left);
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_workspace_with_read_only_directories_succeeds() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("go.mod"), "module example\n").unwrap();
        let cloner = DiskCloner::new(scratch.path().join("copies"));
        let workspace = cloner.clone_workspace(&source).unwrap();
        let ro_dir = workspace.root().join("pkg/mod/example@v1");
        fs::create_dir_all(&ro_dir).unwrap();
        fs::write(ro_dir.join("file.go"), "package example\n").unwrap();
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
        fs::set_permissions(ro_dir.parent().unwrap(), fs::Permissions::from_mode(0o555)).unwrap();
        workspace.delete().unwrap();
    }
}

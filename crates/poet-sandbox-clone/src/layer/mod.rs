//! A layer reads the caller's folder through a read-only share and writes an overlay's upper
//! folder on this machine. Creation walks the source once to freeze its ignore rules for review.
//! Listings and applies read changes from the upper folder.
//!
//! The upper folder is written by the guest's kernel through the file-sharing server. A special file
//! the guest makes is an empty regular file here, with its real type in [`poet_sandbox_upper::OVERRIDE`]; a deleted path
//! is such a file of the character-device type (a whiteout), and a folder that replaced a deleted one
//! carries [`poet_sandbox_upper::OPAQUE`]. The overlay is mounted with redirects, metadata-only copies and the index off,
//! so nothing else is written.

mod checkpoint;
mod diff;
mod kept;
mod state;
#[cfg(all(test, target_os = "macos"))]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use poet_sandbox::{
    Applied, Change, Changeset, CheckpointInfo, Cloner, Conflicts, Discarded, Error, IgnoreFile,
    KeptId, Kind, Layer, Pending, Refusal, Workspace, LAYER_UPPER,
};
use tempfile::TempDir;

use crate::git;

use checkpoint::{
    list_checkpoints, rewind_to_checkpoint, save_checkpoint, validate_checkpoint_name,
};
use diff::{
    below, changed_after, changes, copy_into_upper, keep_paths, lstat, remove_upper, walk_upper,
    write_one,
};
pub use kept::LayerKept;
use state::{
    check_listing, executable, lock, make_layer, now_in, now_seconds, stamp, take_lease, Locked,
    State,
};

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

    /// The base commit, for a patch or a branch.
    fn base(&self) -> Result<String, Error> {
        let base = self.with_state(|state| Ok(state.base.clone()))?;
        match base {
            Some(base) if self.source.join(".git").exists() => Ok(base),
            _ => Err(Error::NotARepository),
        }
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
        let _lease = self.lease_if_unheld()?;
        self.with_state(|state| save_checkpoint(&self.home, &self.upper, &self.source, state, name))
    }

    fn checkpoints(&self) -> Result<Vec<CheckpointInfo>, Error> {
        list_checkpoints(&self.home)
    }

    fn rewind(&mut self, name: &str) -> Result<CheckpointInfo, Error> {
        validate_checkpoint_name(name)?;
        let _lease = self.lease_if_unheld()?;
        let (home, upper, source) = (self.home.clone(), self.upper.clone(), self.source.clone());
        self.with_state(|state| rewind_to_checkpoint(&home, &upper, &source, state, name))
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

//! The ports of the workspace: the folder a command writes to instead of the caller's, and the
//! store of kept copies.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::{Change, Changeset, Entry, Error, IgnoreFile, PolicyProblem};

/// Makes a [`Workspace`]. An adapter clones where the file system can, and copies where it cannot.
pub trait Cloner {
    /// Copies the folder `source` into a workspace of its own. The source is never written to.
    /// Fails with [`Error::WorkspaceCloneFailed`] when `source` is not a folder or cannot be copied;
    /// nothing is left behind.
    fn clone_workspace(&self, source: &Path) -> Result<Box<dyn Workspace>, Error>;
}

/// The id of a kept copy: 32 lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeptId(String);

impl KeptId {
    /// The id `text`, or `None` when it is not 32 lowercase hex digits.
    pub fn parse(text: &str) -> Option<KeptId> {
        (text.len() == 32
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .then(|| KeptId(text.to_string()))
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A new id from the system's randomness.
    pub fn new_random() -> KeptId {
        use std::hash::{BuildHasher, Hasher};
        let half = || {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u128(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
            );
            hasher.finish()
        };
        KeptId(format!("{:016x}{:016x}", half(), half()))
    }
}

impl fmt::Display for KeptId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a listing found: the changes, and the entry each listed path had in the copy
/// then, so an apply writes what was listed and nothing newer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pending {
    /// The changes of the copy.
    pub changeset: Changeset,
    /// Each listed path's entry in the copy when it was listed; `None` for a deleted path.
    pub seen: BTreeMap<PathBuf, Option<Entry>>,
}

impl Pending {
    /// The listing narrowed to the paths of `wanted`, with what was seen of them.
    pub fn only(&self, wanted: &Changeset) -> Pending {
        let changeset = self.changeset.only(wanted);
        let seen = changeset
            .paths()
            .filter_map(|path| {
                self.seen
                    .get(path)
                    .map(|entry| (path.to_path_buf(), *entry))
            })
            .collect();
        Pending { changeset, seen }
    }
}

/// A workspace that is a layer over the caller's folder: the guest sees `lower`, the
/// caller's folder, read-only, with an overlay whose upper folder is `dir/upper` and whose work
/// folder is `dir/work`. Nothing is copied, so a world's start does not depend on the folder's size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// The caller's folder, which the guest reads and never writes.
    pub lower: PathBuf,
    /// The layer's own folder, written by the guest: it holds `upper` and `work`.
    pub dir: PathBuf,
}

/// The folder of a layer's changes, under [`Layer::dir`].
pub const LAYER_UPPER: &str = "upper";
/// The overlay's work folder, under [`Layer::dir`].
pub const LAYER_WORK: &str = "work";

/// Regular expression matching every valid checkpoint name accepted by [`is_checkpoint_name`]:
/// 1 to 64 ASCII letters, digits, `.`, `_` and `-`, excluding `.` and `..`.
pub const CHECKPOINT_NAME_PATTERN: &str = r"^([A-Za-z0-9_-][A-Za-z0-9._-]{0,63}|\.[A-Za-z0-9_-][A-Za-z0-9._-]{0,62}|\.\.[A-Za-z0-9._-]{1,62})$";

/// Whether `name` is a valid checkpoint name: 1 to 64 ASCII letters, digits, `.`, `_` and `-`,
/// and neither `.` nor `..`.
pub fn is_checkpoint_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Metadata for a named checkpoint of a workspace layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointInfo {
    /// The checkpoint's name, as [`is_checkpoint_name`] accepts it.
    pub name: String,
    /// When the checkpoint was saved, in seconds since the Unix epoch.
    pub made: u64,
    /// How many workspace changes the checkpoint holds relative to the caller's folder.
    pub pending: usize,
}

/// A copy of a caller's folder. A command writes to the copy, and the caller reads what changed,
/// applies it, discards it, or deletes the whole copy. Dropping a workspace that is not kept
/// deletes it.
pub trait Workspace: Send {
    /// The folder of the copy: what a command is given in place of the caller's folder. For a
    /// [`Layer`], the folder of its changes, where each changed path is at its own place.
    fn root(&self) -> &Path;

    /// The layer this workspace is, when it is one; `None` for a folder of its own.
    fn layer(&self) -> Option<Layer> {
        None
    }

    /// Holds the copy against every sandbox session until the returned guard is dropped, for a
    /// read of it that no guest may change meanwhile, such as a seed made of its layer. Refused
    /// with [`Error::KeptCopyBusy`] while a session holds it. A copy that no other session can
    /// open holds nothing.
    fn hold(&self) -> Result<Box<dyn Send>, Error> {
        Ok(Box::new(()))
    }

    /// What was added, changed and deleted in the copy since its starting point, with what each
    /// listed path is in the copy now. The starting point of a path is when the copy was made, or
    /// when that path was last applied or discarded.
    fn list(&self) -> Result<Pending, Error>;

    /// What [`Workspace::list`] would list, without what was seen.
    fn changes(&self) -> Result<Changeset, Error> {
        Ok(self.list()?.changeset)
    }

    /// Writes each path of `pending` to the caller's folder, as it was listed, on its own. A path
    /// that is no longer as it was listed is refused with [`Error::ChangeMoved`], and a
    /// path the caller's folder changed where it would write is refused with
    /// [`Error::WorkspaceChanged`] ([`Changeset::split_applicable`]): a folder is not removed while
    /// it holds what the copy did not see. A refused path is not written;
    /// every other path is, and is named in the result when it was not. Each file is written beside
    /// its place first and renamed in last. The starting point moves for the written paths only.
    fn apply(&mut self, pending: &Pending) -> Result<Applied, Error>;

    /// Puts back in the copy the caller's present version of each path of `changes` that is a
    /// change of the copy: a file, a link, a directory, or nothing. Discarding a directory discards
    /// what is below it too. A path the caller's folder changed as well is a conflict: with
    /// [`Conflicts::Take`] it is discarded like the others, and with [`Conflicts::Skip`] it is left
    /// and named. The starting point moves for the discarded paths.
    fn discard(&mut self, changes: &Changeset, conflicts: Conflicts) -> Result<Discarded, Error>;

    /// The copy's changes as one git patch against the base commit.
    fn patch(&self) -> Result<String, Error>;

    /// Patch only current changes also present in `wanted`. An adapter without selection
    /// support must refuse the request instead of exposing the whole copy.
    fn patch_only(&self, _wanted: &Changeset) -> Result<String, Error> {
        Err(Error::WorkspaceFailed(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this workspace cannot export selected changes",
        )))
    }

    /// Creates branch `name` in the project's repository, with one commit on the base commit that
    /// holds the copy's changes. Returns the commit's id.
    fn branch(&self, name: &str) -> Result<String, Error>;

    /// The project's ignore files that speak of the copy's changes: `.git/info/exclude`
    /// first, then the `.gitignore` of every folder above a change, read from the caller's folder,
    /// so a command's change to them does not change what is reviewed. An adapter may give those of
    /// other folders too.
    fn ignore_files(&self) -> Result<Vec<IgnoreFile>, Error>;

    /// Keeps the copy on disk under an id, so it outlives this value. Keeping a kept copy
    /// returns its id.
    fn keep(&mut self) -> Result<KeptId, Error>;

    /// Saves a named snapshot of the copy's current changes, replacing any earlier checkpoint of
    /// the same name. Checkpoints stay with the copy until the copy is deleted.
    fn checkpoint(&self, name: &str) -> Result<CheckpointInfo, Error> {
        let _ = name;
        Err(Error::WorkspaceFailed(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this workspace does not support checkpoints",
        )))
    }

    /// Lists every checkpoint saved on the copy, in name order.
    fn checkpoints(&self) -> Result<Vec<CheckpointInfo>, Error> {
        Err(Error::WorkspaceFailed(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this workspace does not support checkpoints",
        )))
    }

    /// Rewinds the copy to the named checkpoint, undoing all filesystem writes performed after it.
    /// The checkpoint itself stays saved so it can be rewound to repeatedly.
    fn rewind(&mut self, name: &str) -> Result<CheckpointInfo, Error> {
        let _ = name;
        Err(Error::WorkspaceFailed(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this workspace does not support checkpoints",
        )))
    }

    /// Removes what the copy holds of its own at or under each seed path in `paths`, and each
    /// folder made only to hold one, and puts nothing of the caller's folder back: the copy then
    /// shows there what it showed before its guest ran. A path under a folder that is not one of
    /// the layer, such as a link the guest made, has nothing of a seed and is left. Only a
    /// [`Layer`] takes a seed; another copy refuses with [`PolicyProblem::SeedWithoutLayer`].
    fn drop_seeds(&mut self, paths: &[String]) -> Result<(), Error> {
        let _ = paths;
        Err(Error::PolicyInvalid(PolicyProblem::SeedWithoutLayer))
    }

    /// Ends the sandbox session's hold on the copy, once its guest is stopped: a kept
    /// copy's session lease is released, so the copy can be discarded and opened by another session
    /// while the caller still holds this value. A copy with no session has nothing to end.
    fn end_session(&mut self) {}

    /// Removes the copy, unless it is kept: a kept copy stays on disk, and only
    /// [`KeptCopies::delete`] removes it. The caller's folder is as it was.
    fn delete(self: Box<Self>) -> Result<(), Error>;
}

/// One path an apply did not write, and why.
#[derive(Debug)]
pub struct Refusal {
    /// The path, relative to the folder.
    pub path: PathBuf,
    /// Why it was not written: [`Error::ChangeMoved`] or [`Error::WorkspaceChanged`].
    pub error: Error,
}

/// What an apply wrote, and the paths it refused.
#[derive(Debug, Default)]
pub struct Applied {
    /// The changes written to the caller's folder.
    pub written: Changeset,
    /// Each path listed but not written, in path order.
    pub refused: Vec<Refusal>,
}

/// What a discard does with a path that the caller's folder changed as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflicts {
    /// Discard it: the caller's present version wins. For a path the caller names.
    Take,
    /// Leave it, and name it in the result. For a discard of every change, which must not decide a
    /// conflict for the caller.
    Skip,
}

/// What a discard discarded, and the conflicts it left.
#[derive(Debug, Default)]
pub struct Discarded {
    /// The changes discarded in the copy.
    pub discarded: Changeset,
    /// The conflicts left, in path order; empty unless [`Conflicts::Skip`] was given.
    pub skipped: Vec<PathBuf>,
}

/// One kept copy, as [`KeptCopies::list`] gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptInfo {
    /// Its id.
    pub id: KeptId,
    /// The folder it is a copy of.
    pub source: PathBuf,
    /// When it was kept, in seconds since the Unix epoch.
    pub made: u64,
}

/// The store of kept copies. Any number of processes may use it at once: each operation
/// that writes a copy's state holds that copy's lock while it runs.
pub trait KeptCopies: Send + Sync {
    /// Every kept copy, in id order.
    fn list(&self) -> Result<Vec<KeptInfo>, Error>;

    /// The kept copy `id`'s source and time, reading no other copy. Refused with
    /// [`Error::KeptCopyUnknown`] when there is none.
    fn info(&self, id: &KeptId) -> Result<KeptInfo, Error>;

    /// The kept copy `id`, to list, apply and discard without a guest.
    fn open(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error>;

    /// The kept copy `id` for a sandbox session, which holds its lease until the session ends
    /// ([`Workspace::end_session`]) or the workspace is dropped. Refused with [`Error::KeptCopyBusy`]
    /// when a session already holds it.
    fn open_for_session(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error>;

    /// Removes the kept copy `id`. Refused with [`Error::KeptCopyBusy`] while a session holds it.
    fn delete(&self, id: &KeptId) -> Result<(), Error>;
}

/// What was applied and discarded through a [`Changes`] handle, for the receipt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangesLog {
    /// Every path applied, in the order applied.
    pub applied: Vec<Change>,
    /// Every path discarded, in the order discarded.
    pub discarded: Vec<Change>,
}

/// A handle to one copy's changes, shared by a sandbox session and any thread of its caller
///: it lists, applies and discards while another thread waits for a command.
#[derive(Clone)]
pub struct Changes {
    workspace: Arc<Mutex<Option<Box<dyn Workspace>>>>,
    log: Arc<Mutex<ChangesLog>>,
    /// The paths of the copy's seeds, relative to it: never applied, and discarded before the copy
    /// is kept.
    seeds: Arc<Vec<String>>,
}

impl fmt::Debug for Changes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Changes").finish_non_exhaustive()
    }
}

/// The error of a handle whose copy was deleted.
fn gone() -> Error {
    Error::WorkspaceFailed(std::io::Error::other("the copy was deleted"))
}

impl Changes {
    /// A handle to `workspace`.
    pub fn new(workspace: Box<dyn Workspace>) -> Changes {
        Changes {
            workspace: Arc::new(Mutex::new(Some(workspace))),
            log: Arc::default(),
            seeds: Arc::default(),
        }
    }

    /// This handle, for a copy with seeds at `paths`: what lies at or under one is never applied
    /// ([`Changes::apply`]) or kept ([`Changes::keep`]).
    pub fn with_seeds(mut self, paths: Vec<String>) -> Changes {
        self.seeds = Arc::new(paths);
        self
    }

    /// `pending` less every path at or under a seed's path.
    fn without_seeds(&self, pending: &Pending) -> Pending {
        let under = |path: &Path| self.seeds.iter().any(|seed| path.starts_with(seed));
        let keep = |changes: &[Change]| -> Vec<Change> {
            changes
                .iter()
                .filter(|change| !under(&change.path))
                .cloned()
                .collect()
        };
        Pending {
            changeset: Changeset {
                added: keep(&pending.changeset.added),
                changed: keep(&pending.changeset.changed),
                deleted: keep(&pending.changeset.deleted),
            },
            seen: pending
                .seen
                .iter()
                .filter(|(path, _)| !under(path))
                .map(|(path, entry)| (path.clone(), *entry))
                .collect(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Box<dyn Workspace>>> {
        self.workspace.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn with<T>(
        &self,
        work: impl FnOnce(&mut dyn Workspace) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut guard = self.lock();
        let workspace = guard.as_mut().ok_or_else(gone)?;
        work(&mut **workspace)
    }

    /// The folder of the copy.
    pub fn root(&self) -> Result<PathBuf, Error> {
        self.with(|workspace| Ok(workspace.root().to_path_buf()))
    }

    /// See [`Workspace::list`].
    pub fn list(&self) -> Result<Pending, Error> {
        self.with(|workspace| workspace.list())
    }

    /// See [`Workspace::apply`]. What it wrote is kept for the receipt. A path at or under a
    /// seed's path is left out: it is an ignored change.
    pub fn apply(&self, pending: &Pending) -> Result<Applied, Error> {
        let pending = self.without_seeds(pending);
        let applied = self.with(|workspace| workspace.apply(&pending))?;
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        log.applied.extend(all(&applied.written));
        Ok(applied)
    }

    /// See [`Workspace::discard`]. What it discarded is kept for the receipt.
    pub fn discard(&self, changes: &Changeset, conflicts: Conflicts) -> Result<Discarded, Error> {
        let discarded = self.with(|workspace| workspace.discard(changes, conflicts))?;
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        log.discarded.extend(all(&discarded.discarded));
        Ok(discarded)
    }

    /// See [`Workspace::patch`].
    pub fn patch(&self) -> Result<String, Error> {
        self.with(|workspace| workspace.patch())
    }

    /// See [`Workspace::branch`].
    pub fn branch(&self, name: &str) -> Result<String, Error> {
        self.with(|workspace| workspace.branch(name))
    }

    /// See [`Workspace::keep`]. In a copy with seeds, what lies at or under a seed's path is
    /// dropped first ([`Workspace::drop_seeds`]), so the kept copy holds nothing a seed showed or
    /// the guest wrote over one: its patch, its apply and a later session never see it. It is not
    /// a discard, which would put the caller's hidden files back into the copy, and it is not
    /// logged as one, since it was never reviewed.
    pub fn keep(&self) -> Result<KeptId, Error> {
        self.with(|workspace| {
            if !self.seeds.is_empty() {
                workspace.drop_seeds(&self.seeds)?;
            }
            workspace.keep()
        })
    }

    /// See [`Workspace::ignore_files`].
    pub fn ignore_files(&self) -> Result<Vec<IgnoreFile>, Error> {
        self.with(|workspace| workspace.ignore_files())
    }

    /// See [`Workspace::checkpoint`].
    pub fn checkpoint(&self, name: &str) -> Result<CheckpointInfo, Error> {
        self.with(|workspace| workspace.checkpoint(name))
    }

    /// See [`Workspace::checkpoints`].
    pub fn checkpoints(&self) -> Result<Vec<CheckpointInfo>, Error> {
        self.with(|workspace| workspace.checkpoints())
    }

    /// See [`Workspace::rewind`].
    pub fn rewind(&self, name: &str) -> Result<CheckpointInfo, Error> {
        self.with(|workspace| workspace.rewind(name))
    }

    /// What was applied and discarded through this handle and its clones so far.
    pub fn log(&self) -> ChangesLog {
        self.log.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Ends the sandbox session's hold on the copy, see [`Workspace::end_session`].
    pub(crate) fn end_session(&self) {
        if let Some(workspace) = self.lock().as_mut() {
            workspace.end_session();
        }
    }

    /// Removes the copy, unless it is kept, in which case it stays for a later open. Every handle
    /// to it fails from then on.
    pub fn delete(&self) -> Result<(), Error> {
        match self.lock().take() {
            Some(workspace) => workspace.delete(),
            None => Ok(()),
        }
    }
}

/// Every change of `set`, added, changed and deleted, in that order.
fn all(set: &Changeset) -> impl Iterator<Item = Change> + '_ {
    set.added
        .iter()
        .chain(&set.changed)
        .chain(&set.deleted)
        .cloned()
}

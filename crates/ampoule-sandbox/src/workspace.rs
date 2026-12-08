//! The ports of the workspace: the folder a command writes to instead of the caller's, and the
//! store of kept copies (ADR 0005, ADR 0053).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::{Change, Changeset, Entry, Error, IgnoreFile};

/// Makes a [`Workspace`]. An adapter clones where the file system can, and copies where it cannot.
pub trait Cloner {
    /// Copies the folder `source` into a workspace of its own. The source is never written to.
    /// Fails with [`Error::WorkspaceCloneFailed`] when `source` is not a folder or cannot be copied;
    /// nothing is left behind.
    fn clone_workspace(&self, source: &Path) -> Result<Box<dyn Workspace>, Error>;
}

/// The id of a kept copy: 32 lowercase hex digits (ADR 0053).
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

/// What a listing found (ADR 0053): the changes, and the entry each listed path had in the copy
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

/// What a refresh took into a copy from its source, and the paths both sides changed, which it left
/// (ADR 0053).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refreshed {
    /// What the source changed, now in the copy too.
    pub taken: Changeset,
    /// Paths the source and the copy both changed since the copy's starting point, in path order.
    pub conflicts: Vec<PathBuf>,
}

/// What a publish wrote to a copy's source: all its changes, or none (ADR 0053).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Published {
    /// What was written; empty when there were conflicts.
    pub published: Changeset,
    /// Paths the source changed meanwhile that the copy changed too, in path order. When there is
    /// one, nothing was published.
    pub conflicts: Vec<PathBuf>,
}

/// Who published a path to a kept copy, which keeps it (ADR 0053).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    /// The sandbox session that ran the command.
    pub session: String,
    /// The command's place in its session, from 0.
    pub command: usize,
}

/// A copy of a caller's folder. A command writes to the copy, and the caller reads what changed,
/// applies it, reverts it, or discards the whole copy. Dropping a workspace that is not kept
/// discards it.
pub trait Workspace: Send {
    /// The folder of the copy: what a command is given in place of the caller's folder.
    fn root(&self) -> &Path;

    /// What was added, changed and deleted in the copy since its starting point, with what each
    /// listed path is in the copy now. The starting point of a path is when the copy was made, or
    /// when that path was last applied, reverted, refreshed or published.
    fn list(&self) -> Result<Pending, Error>;

    /// What [`Workspace::list`] would list, without what was seen.
    fn changes(&self) -> Result<Changeset, Error> {
        Ok(self.list()?.changeset)
    }

    /// Writes each path of `pending` to the caller's folder, as it was listed, on its own (ADR
    /// 0063). A path that is no longer as it was listed is refused with [`Error::ChangeMoved`], and a
    /// path the caller's folder changed where it would write is refused with
    /// [`Error::WorkspaceChanged`] ([`Changeset::check_applicable`]). A refused path is not written;
    /// every other path is, and is named in the result when it was not. Each file is written beside
    /// its place first and renamed in last. The starting point moves for the written paths only.
    fn apply(&mut self, pending: &Pending) -> Result<Applied, Error>;

    /// Puts back in the copy the caller's present version of each path of `changes` that is a
    /// change of the copy: a file, a link, a directory, or nothing. Reverting a directory reverts
    /// what is below it too. A path the caller's folder changed as well is a conflict: with
    /// [`Conflicts::Take`] it is reverted like the others, and with [`Conflicts::Skip`] it is left
    /// and named (ADR 0063). The starting point moves for the reverted paths.
    fn revert(&mut self, changes: &Changeset, conflicts: Conflicts) -> Result<Reverted, Error>;

    /// The copy's changes as one git patch against the base commit (ADR 0063).
    fn patch(&self) -> Result<String, Error>;

    /// Creates branch `name` in the project's repository, with one commit on the base commit that
    /// holds the copy's changes (ADR 0063). Returns the commit's id.
    fn branch(&self, name: &str) -> Result<String, Error>;

    /// Takes into the copy every path its source changed since the starting point, where the copy
    /// did not change it, and names the paths both changed, which it leaves.
    fn refresh(&mut self) -> Result<Refreshed, Error>;

    /// Writes all the copy's changes to its source, or none: a path the source changed meanwhile
    /// that the copy changed too refuses the whole publish and is named. Each written path is
    /// recorded with `by` when the source is a kept copy.
    fn publish(&mut self, by: &Provenance) -> Result<Published, Error>;

    /// The project's ignore files as they were when the copy was made (ADR 0025): every
    /// `.gitignore`, and `.git/info/exclude` first. A command's later change to them does not change
    /// this.
    fn ignore_files(&self) -> &[IgnoreFile];

    /// Keeps the copy on disk under an id, so it outlives this value (ADR 0053). Keeping a kept copy
    /// returns its id.
    fn keep(&mut self) -> Result<KeptId, Error>;

    /// Removes the copy, unless it is kept: a kept copy stays on disk, and only
    /// [`KeptCopies::discard`] removes it. The caller's folder is as it was.
    fn discard(self: Box<Self>) -> Result<(), Error>;
}

/// One path an apply did not write, and why (ADR 0063).
#[derive(Debug)]
pub struct Refusal {
    /// The path, relative to the folder.
    pub path: PathBuf,
    /// Why it was not written: [`Error::ChangeMoved`] or [`Error::WorkspaceChanged`].
    pub error: Error,
}

/// What an apply wrote, and the paths it refused (ADR 0063).
#[derive(Debug, Default)]
pub struct Applied {
    /// The changes written to the caller's folder.
    pub written: Changeset,
    /// Each path listed but not written, in path order.
    pub refused: Vec<Refusal>,
}

/// What a revert does with a path that the caller's folder changed as well (ADR 0063).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflicts {
    /// Revert it: the caller's present version wins (ADR 0053). For a path the caller names.
    Take,
    /// Leave it, and name it in the result. For a revert of every change, which must not decide a
    /// conflict for the caller.
    Skip,
}

/// What a revert reverted, and the conflicts it left (ADR 0063).
#[derive(Debug, Default)]
pub struct Reverted {
    /// The changes reverted in the copy.
    pub reverted: Changeset,
    /// The conflicts left, in path order; empty unless [`Conflicts::Skip`] was given.
    pub skipped: Vec<PathBuf>,
}

/// One kept copy, as [`KeptCopies::list`] gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptInfo {
    /// Its id.
    pub id: KeptId,
    /// The folder it is a copy of: the caller's folder, or its parent's copy for a fork.
    pub source: PathBuf,
    /// Its parent, for a fork.
    pub parent: Option<KeptId>,
    /// When it was kept, in seconds since the Unix epoch.
    pub made: u64,
    /// Its forks.
    pub forks: Vec<KeptId>,
}

/// The store of kept copies (ADR 0053). Any number of processes may use it at once: each operation
/// that writes a copy's state holds that copy's lock while it runs.
pub trait KeptCopies: Send + Sync {
    /// Every kept copy, in id order.
    fn list(&self) -> Result<Vec<KeptInfo>, Error>;

    /// The kept copy `id`, to list, apply and revert without a guest.
    fn open(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error>;

    /// The kept copy `id` for a sandbox session, which holds its lease while the workspace lives.
    /// Refused with [`Error::KeptCopyBusy`] when a session already holds it.
    fn open_for_session(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error>;

    /// A new kept copy cloned from `parent`, whose source is `parent`'s copy.
    fn fork(&self, parent: &KeptId) -> Result<KeptId, Error>;

    /// Removes the kept copy `id`. Refused with [`Error::KeptCopyBusy`] while a session holds it or
    /// it has forks.
    fn discard(&self, id: &KeptId) -> Result<(), Error>;
}

/// What was applied and reverted through a [`Changes`] handle, for the receipt (ADR 0053).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangesLog {
    /// Every path applied, in the order applied.
    pub applied: Vec<Change>,
    /// Every path reverted, in the order reverted.
    pub reverted: Vec<Change>,
}

/// A handle to one copy's changes, shared by a sandbox session and any thread of its caller
/// (ADR 0053): it lists, applies and reverts while another thread waits for a command.
#[derive(Clone)]
pub struct Changes {
    workspace: Arc<Mutex<Option<Box<dyn Workspace>>>>,
    log: Arc<Mutex<ChangesLog>>,
    /// Whether the copy was changed on the host since a guest last forgot what it cached of it
    /// (ADR 0057).
    stale: Arc<std::sync::atomic::AtomicBool>,
}

impl fmt::Debug for Changes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Changes").finish_non_exhaustive()
    }
}

/// The error of a handle whose copy was discarded.
fn gone() -> Error {
    Error::WorkspaceFailed(std::io::Error::other("the copy was discarded"))
}

impl Changes {
    /// A handle to `workspace`.
    pub fn new(workspace: Box<dyn Workspace>) -> Changes {
        Changes {
            workspace: Arc::new(Mutex::new(Some(workspace))),
            log: Arc::default(),
            stale: Arc::default(),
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

    /// See [`Workspace::apply`]. What it wrote is kept for the receipt.
    pub fn apply(&self, pending: &Pending) -> Result<Applied, Error> {
        let applied = self.with(|workspace| workspace.apply(pending))?;
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        log.applied.extend(all(&applied.written));
        Ok(applied)
    }

    /// See [`Workspace::revert`]. What it reverted is kept for the receipt.
    pub fn revert(&self, changes: &Changeset, conflicts: Conflicts) -> Result<Reverted, Error> {
        let reverted = self.with(|workspace| workspace.revert(changes, conflicts))?;
        self.mark_stale(!reverted.reverted.is_empty());
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        log.reverted.extend(all(&reverted.reverted));
        Ok(reverted)
    }

    /// See [`Workspace::patch`].
    pub fn patch(&self) -> Result<String, Error> {
        self.with(|workspace| workspace.patch())
    }

    /// See [`Workspace::branch`].
    pub fn branch(&self, name: &str) -> Result<String, Error> {
        self.with(|workspace| workspace.branch(name))
    }

    /// See [`Workspace::refresh`].
    pub fn refresh(&self) -> Result<Refreshed, Error> {
        let refreshed = self.with(|workspace| workspace.refresh())?;
        self.mark_stale(!refreshed.taken.is_empty());
        Ok(refreshed)
    }

    fn mark_stale(&self, changed: bool) {
        if changed {
            self.stale.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Whether the copy was changed on the host since the last call, which clears it: a guest that
    /// has the copy open must forget what it cached before it reads again (ADR 0057).
    pub(crate) fn take_stale(&self) -> bool {
        self.stale.swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    /// See [`Workspace::publish`].
    pub fn publish(&self, by: &Provenance) -> Result<Published, Error> {
        self.with(|workspace| workspace.publish(by))
    }

    /// See [`Workspace::keep`].
    pub fn keep(&self) -> Result<KeptId, Error> {
        self.with(|workspace| workspace.keep())
    }

    /// The project's ignore files as the copy was made.
    pub fn ignore_files(&self) -> Result<Vec<IgnoreFile>, Error> {
        self.with(|workspace| Ok(workspace.ignore_files().to_vec()))
    }

    /// What was applied and reverted through this handle and its clones so far.
    pub fn log(&self) -> ChangesLog {
        self.log.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Removes the copy, unless it is kept, in which case it stays for a later open. Every handle
    /// to it fails from then on.
    pub fn discard(&self) -> Result<(), Error> {
        match self.lock().take() {
            Some(workspace) => workspace.discard(),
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

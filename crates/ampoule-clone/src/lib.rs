//! The workspace adapter of ampoule: a [`Cloner`] that copies a folder on this machine, cloning
//! (copy-on-write) where the file system can and copying where it cannot, and a [`Workspace`] that
//! reads what changed from the files' change times and applies it (ADR 0005). It holds no rule of
//! its own: what changed and whether it may be applied are decided by `ampoule-sandbox`.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod copy;
mod parallel;
mod snapshot;
mod sys;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Changeset, Cloner, Error, IgnoreFile, Kind, Snapshot, Workspace};
use tempfile::TempDir;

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
}

impl DiskCloner {
    /// A cloner that clones where it can. `base` is made if it is not there.
    pub fn new(base: impl Into<PathBuf>) -> DiskCloner {
        DiskCloner {
            base: base.into(),
            strategy: Strategy::Clone,
        }
    }

    /// A cloner with the strategy `strategy`.
    pub fn with_strategy(base: impl Into<PathBuf>, strategy: Strategy) -> DiskCloner {
        DiskCloner {
            base: base.into(),
            strategy,
        }
    }
}

impl Cloner for DiskCloner {
    fn clone_workspace(&self, source: &Path) -> Result<Box<dyn Workspace>, Error> {
        make(self, source).map(|workspace| Box::new(workspace) as Box<dyn Workspace>)
    }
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
    let root = dir.path().join("root");
    copy::copy_tree(source, &root, cloner.strategy).map_err(failed)?;
    let source_before = snapshot::take(source).map_err(failed)?;
    let copy_before = snapshot::take(&root).map_err(failed)?;
    // A change after this point gets a later change time than every file recorded above, on a file
    // system whose clock is coarse too.
    snapshot::wait_for_next_tick(dir.path()).map_err(failed)?;
    let ignore_files = ignore_files(&root, &copy_before).map_err(failed)?;
    Ok(DiskWorkspace {
        dir,
        root,
        source: source.to_path_buf(),
        source_before,
        copy_before,
        ignore_files,
    })
}

/// The project's ignore files in the copy just made, which is the project as it was (ADR 0028):
/// `.git/info/exclude` first, then every `.gitignore` found in `snapshot`, in path order.
fn ignore_files(root: &Path, snapshot: &Snapshot) -> io::Result<Vec<IgnoreFile>> {
    let read = |path: &Path| -> io::Result<String> {
        Ok(String::from_utf8_lossy(&fs::read(root.join(path))?).into_owned())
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

/// A copy of a folder, made by [`DiskCloner`]. Dropping it removes the copy.
#[derive(Debug)]
pub struct DiskWorkspace {
    dir: TempDir,
    root: PathBuf,
    source: PathBuf,
    /// The caller's folder when the copy was made, or at the last apply.
    source_before: Snapshot,
    /// The copy when it was made, or at the last apply.
    copy_before: Snapshot,
    /// The ignore files when the copy was made.
    ignore_files: Vec<IgnoreFile>,
}

impl Workspace for DiskWorkspace {
    fn root(&self) -> &Path {
        &self.root
    }

    fn changes(&self) -> Result<Changeset, Error> {
        let now = snapshot::take(&self.root).map_err(Error::WorkspaceFailed)?;
        Ok(Changeset::between(&self.copy_before, &now))
    }

    fn apply(&mut self, wanted: &Changeset) -> Result<Changeset, Error> {
        let changes = self.changes()?.only(wanted);
        let current = snapshot::take(&self.source).map_err(Error::WorkspaceFailed)?;
        changes.check_applicable(&self.source_before, &current)?;
        copy::apply(&changes, &self.root, &self.source).map_err(Error::WorkspaceFailed)?;
        self.source_before = snapshot::take(&self.source).map_err(Error::WorkspaceFailed)?;
        self.copy_before = snapshot::take(&self.root).map_err(Error::WorkspaceFailed)?;
        snapshot::wait_for_next_tick(self.dir.path()).map_err(Error::WorkspaceFailed)?;
        Ok(changes)
    }

    fn ignore_files(&self) -> &[IgnoreFile] {
        &self.ignore_files
    }

    fn discard(self: Box<Self>) -> Result<(), Error> {
        self.dir.close().map_err(Error::WorkspaceFailed)
    }
}

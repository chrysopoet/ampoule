//! The ports of the workspace: the folder a command writes to instead of the caller's.

use std::path::Path;

use crate::{Changeset, Error, IgnoreFile};

/// Makes a [`Workspace`]. An adapter clones where the file system can, and copies where it cannot.
pub trait Cloner {
    /// Copies the folder `source` into a workspace of its own. The source is never written to.
    /// Fails with [`Error::WorkspaceCloneFailed`] when `source` is not a folder or cannot be copied;
    /// nothing is left behind.
    fn clone_workspace(&self, source: &Path) -> Result<Box<dyn Workspace>, Error>;
}

/// A copy of a caller's folder. A command writes to the copy, and the caller reads what changed,
/// applies it, or discards it. Dropping a workspace discards it.
pub trait Workspace {
    /// The folder of the copy: what a command is given in place of the caller's folder.
    fn root(&self) -> &Path;

    /// What was added, changed and deleted in the copy since it was made, or since the last
    /// [`Workspace::apply`].
    fn changes(&self) -> Result<Changeset, Error>;

    /// Writes to the caller's folder those of `changes` that are changes of the copy, and returns
    /// them; a path that is not a change of the copy is left alone. It first checks
    /// [`Changeset::check_applicable`] and refuses with [`Error::WorkspaceChanged`] before writing
    /// anything. A caller passes the changes it reviewed (ADR 0025), or all of [`Workspace::changes`].
    fn apply(&mut self, changes: &Changeset) -> Result<Changeset, Error>;

    /// The project's ignore files as they were when the copy was made (ADR 0025): every
    /// `.gitignore`, and `.git/info/exclude` first. A command's later change to them does not change
    /// this.
    fn ignore_files(&self) -> &[IgnoreFile];

    /// Removes the copy. The caller's folder is as it was.
    fn discard(self: Box<Self>) -> Result<(), Error>;
}

//! The ports of the workspace: the folder a command writes to instead of the caller's.

use std::path::Path;

use crate::{Changeset, Error};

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

    /// Makes the caller's folder equal the copy's changes, and returns them. It first checks
    /// [`Changeset::check_applicable`] and refuses with [`Error::WorkspaceChanged`] before writing
    /// anything.
    fn apply(&mut self) -> Result<Changeset, Error>;

    /// Removes the copy. The caller's folder is as it was.
    fn discard(self: Box<Self>) -> Result<(), Error>;
}

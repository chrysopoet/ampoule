//! The lock (ADR 0042): the rows of the packs a user resolved on this machine, in the catalog's own
//! text, in a file beside the policy. A run reads the policy's exact versions and takes each pack's
//! rows from the shipped catalog or from the lock; nothing is resolved or downloaded for that. The
//! file is written by [`add_to_lock`] and never by hand.

use std::fs;
use std::io;
use std::path::Path;

use crate::{Catalog, Pack, ToolchainError};

/// The first lines of a lock file.
const HEADER: &str =
    "# The packs resolved on this machine (ADR 0042), in the catalog's own form.\n\
# Written by `ampoule toolchain lock`; do not edit by hand.\n";

/// Reads the lock at `path`. A lock that is not there is an empty one: nothing is pinned yet. A row
/// that cannot be read is [`ToolchainError::CatalogInvalid`], with the line of the file.
pub fn read_lock(path: &Path) -> Result<Catalog, ToolchainError> {
    match fs::read_to_string(path) {
        Ok(text) => Catalog::parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Catalog::default()),
        Err(error) => Err(ToolchainError::StoreFailed(error)),
    }
}

/// Puts `pack` in the lock at `path`, in place of a pack of the same tool, version and architecture,
/// and keeps the others. The file is made if it is not there, and written whole beside its name and
/// renamed, so an interruption leaves the lock as it was.
pub fn add_to_lock(path: &Path, pack: &Pack) -> Result<(), ToolchainError> {
    let mut lock = read_lock(path)?;
    lock.insert(Pack {
        resolved: false,
        ..pack.clone()
    });
    let text = format!("{HEADER}{}", lock.render());
    let store = ToolchainError::StoreFailed;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(store)?;
    }
    let part = path.with_extension("lock.part");
    fs::write(&part, text)
        .and_then(|()| fs::rename(&part, path))
        .map_err(|error| {
            let _ = fs::remove_file(&part);
            ToolchainError::StoreFailed(error)
        })
}

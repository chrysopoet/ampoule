//! The [`Host`] port of potion on the machine (ADR f4mr, in the repository's `docs/adr/`): folders
//! the caller names, one for each kind, version and architecture, and the digest of each tree.
//!
//! The digest is carboy's, the one `potion-store` keeps a pack under, worked out without writing an
//! image: so a folder on the host is used only when it is, file for file, the locked pack.

use std::path::{Path, PathBuf};

use crate::core::{Digest, Host, HostFolder, Kind};
use poet_vm_image::build::{self, BuildError};

/// The digest of the tree at `folder`, as the store would give it, with no image written.
pub fn digest_of(folder: &Path) -> Result<Digest, BuildError> {
    build::digest(&poet_vm_layer::DirSource::new(folder))
}

/// Folders on the host, each named by the caller for one kind, version and architecture.
#[derive(Debug, Clone, Default)]
pub struct FolderHost {
    folders: Vec<(Kind, String, String, PathBuf)>,
}

impl FolderHost {
    /// A host with no folders named.
    pub fn new() -> FolderHost {
        FolderHost::default()
    }

    /// The host with `folder` as the place it may keep `version` of `kind` for `arch`.
    pub fn with(
        mut self,
        kind: Kind,
        version: &str,
        arch: &str,
        folder: impl Into<PathBuf>,
    ) -> FolderHost {
        self.folders
            .push((kind, version.to_string(), arch.to_string(), folder.into()));
        self
    }
}

impl Host for FolderHost {
    /// The named folder and its digest. A folder that is not there, or whose tree cannot be read,
    /// is `None`: the host is a cache, so potion goes on to the install world.
    fn find(&self, kind: Kind, version: &str, arch: &str) -> Option<HostFolder> {
        let (_, _, _, folder) = self
            .folders
            .iter()
            .find(|(k, v, a, _)| *k == kind && v == version && a == arch)?;
        if !folder.is_dir() {
            return None;
        }
        let digest = digest_of(folder).ok()?;
        Some(HostFolder {
            folder: folder.clone(),
            digest,
        })
    }
}

//! The store of potion on the machine (ADR f4mr, in the repository's `docs/adr/`): a pack is kept as
//! a carboy image named by its digest, in one folder the caller gives.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::core::{from_hex, hex, Digest, Kept, Store, StoreError};
use poet_vm_image::build::{BuildError, SinkErrorKind};
use poet_vm_layer::FsError;

mod tree;

/// Key for diagnostics and indexes, alongside the consumer's source revision.
/// A point-in-time check, not a lease on the underlying images.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BuildContext {
    packs: Vec<crate::core::LockedPack>,
    target: String,
    features: std::collections::BTreeSet<String>,
}

/// One operation the host approves for this exact pack. Supply alternatives in
/// preference order and only for the target architecture and allowed versions.
#[derive(Debug)]
pub struct Capability<'a> {
    /// Full identity from a trusted lock, including version and architecture.
    pub pack: &'a crate::core::LockedPack,
    /// Host-defined operation name.
    pub operation: &'a str,
}

/// A checked choice. Use the retained mapping, never reopen the path on trust.
pub struct Selected<'a> {
    /// The matching host declaration.
    pub capability: &'a Capability<'a>,
    /// The immutable image verified during selection.
    pub image: poet_vm_layer::MappedImage,
}

/// A private destination per publication, including same-process concurrent installs.
struct Staging(PathBuf);

impl Staging {
    fn new(root: &Path) -> Result<Self, StoreError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!(".keep-{}-{id}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io(e)),
            }
        }
    }

    fn image(&self) -> PathBuf {
        self.0.join("pack.img")
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.image());
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// The packs of a store folder, one carboy image each, named by digest.
#[derive(Debug, Clone)]
pub struct FolderStore {
    root: PathBuf,
}

impl FolderStore {
    /// Verify every active pack before deriving a key. Pass the complete active
    /// lock, target and explicit features, or None for any unresolved input.
    /// A known empty feature set is distinct from an unknown one.
    pub fn build_context(
        &self,
        lock: Option<&crate::core::Lock>,
        target: Option<&str>,
        features: Option<&[&str]>,
    ) -> Result<Option<BuildContext>, StoreError> {
        let (Some(lock), Some(target), Some(features)) = (lock, target, features) else {
            return Ok(None);
        };
        if lock.packs().is_empty()
            || target.trim().is_empty()
            || features.iter().any(|name| name.trim().is_empty())
        {
            return Ok(None);
        }
        for pack in lock.packs() {
            self.verified_image(&pack.digest)?;
        }
        Ok(Some(BuildContext {
            packs: lock.packs().to_vec(),
            target: target.to_owned(),
            features: features.iter().map(|name| (*name).to_owned()).collect(),
        }))
    }

    /// Pick the first verified alternative for an operation without installing.
    /// Missing and corrupt images are unavailable. Propagate other store errors.
    pub fn select<'a>(
        &self,
        operation: &str,
        allowed: &'a [Capability<'a>],
    ) -> Result<Option<Selected<'a>>, StoreError> {
        for capability in allowed {
            if operation.is_empty() || capability.operation != operation {
                continue;
            }
            match self.verified_image(&capability.pack.digest) {
                Ok(image) => return Ok(Some(Selected { capability, image })),
                Err(StoreError::NotFound | StoreError::Corrupt) => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// A store in `root`, which is made when a pack is first kept.
    pub fn new(root: impl Into<PathBuf>) -> FolderStore {
        FolderStore { root: root.into() }
    }

    /// Where the pack of `digest` is kept.
    pub fn image_path(&self, digest: &Digest) -> PathBuf {
        self.root.join(format!("{}.img", hex(digest)))
    }

    /// Map a kept pack for direct use, checking its structure and recomputing
    /// the tree digest from its contents. Keep the mapping while using the pack.
    pub fn verified_image(
        &self,
        digest: &Digest,
    ) -> Result<poet_vm_layer::MappedImage, StoreError> {
        let path = self.image_path(digest);
        if !path.is_file() {
            return Err(StoreError::NotFound);
        }
        let mapped = poet_vm_layer::MappedImage::open(&path).map_err(from_fs)?;
        let image = mapped.image();
        if image.digest() != *digest {
            return Err(StoreError::Corrupt);
        }
        // A digest build has no shared inputs, so even shared-capable sources
        // must supply the actual bytes of every file.
        let source = poet_vm_image::place::ImageSource::new(&image, 0);
        if poet_vm_image::build::digest(&source).map_err(|_| StoreError::Corrupt)? != *digest {
            return Err(StoreError::Corrupt);
        }
        Ok(mapped)
    }
}

pub(crate) fn io(e: std::io::Error) -> StoreError {
    match e.kind() {
        std::io::ErrorKind::StorageFull => StoreError::DiskFull,
        _ => StoreError::Io {
            detail: e.to_string(),
        },
    }
}

fn from_fs(e: FsError) -> StoreError {
    match e {
        FsError::Build(BuildError::Sink(sink)) if sink.kind == SinkErrorKind::Full => {
            StoreError::DiskFull
        }
        FsError::Image(poet_vm_image::Error::UnsupportedVersion { found })
            if found < poet_vm_image::VERSION =>
        {
            StoreError::Outdated
        }
        FsError::Image(poet_vm_image::Error::UnsupportedVersion { .. }) => StoreError::Newer,
        FsError::Image(_) => StoreError::Corrupt,
        other => StoreError::Io {
            detail: other.to_string(),
        },
    }
}

impl Store for FolderStore {
    fn keep(&self, folder: &Path) -> Result<Digest, StoreError> {
        std::fs::create_dir_all(&self.root).map_err(io)?;
        let staging = Staging::new(&self.root)?;
        let temp = staging.image();
        let made = poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(folder), &temp)
            .map_err(from_fs)?;
        let target = self.image_path(&made.digest);
        // The same folder, kept before: the pack is there and the new image is not needed, unless
        // the one there is in an older format, which the new image replaces (ADR f4mr).
        if !target.exists() || self.check(&made.digest) == Err(StoreError::Outdated) {
            if let Err(error) = std::fs::rename(&temp, &target) {
                // Another publisher may have finished while this attempt was staging.
                if self.check(&made.digest).is_err() {
                    return Err(io(error));
                }
            }
        }
        Ok(made.digest)
    }

    /// Each file of the folder named `<digest>.img`, with its size and its time of last change,
    /// which is when it was kept: an image is written once and never changed. Any other file,
    /// such as the temporary image of a `keep` under way, is not a pack. A folder not made yet
    /// holds none.
    fn list(&self) -> Result<Vec<Kept>, StoreError> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io(e)),
        };
        let mut kept = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io)?;
            let name = entry.file_name();
            let Some(digest) = name
                .to_str()
                .and_then(|n| n.strip_suffix(".img"))
                .and_then(from_hex)
            else {
                continue;
            };
            let meta = entry.metadata().map_err(io)?;
            if !meta.is_file() {
                continue;
            }
            kept.push(Kept {
                digest,
                bytes: meta.len(),
                kept: meta.modified().map_err(io)?,
            });
        }
        Ok(kept)
    }

    /// Removes the pack's image. A world that mapped it keeps its pages until it unmaps them, on
    /// Linux and macOS; on Windows the removal is refused while it is mapped, an `Io` error.
    fn remove(&self, digest: &Digest) -> Result<u64, StoreError> {
        let path = self.image_path(digest);
        let bytes = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => return Err(StoreError::NotFound),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(StoreError::NotFound),
            Err(e) => return Err(io(e)),
        };
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StoreError::NotFound),
            Err(e) => Err(io(e)),
        }
    }

    fn check(&self, digest: &Digest) -> Result<(), StoreError> {
        let path = self.image_path(digest);
        if !path.is_file() {
            return Err(StoreError::NotFound);
        }
        let mapped = poet_vm_layer::MappedImage::open(&path).map_err(from_fs)?;
        if mapped.image().digest() == *digest {
            Ok(())
        } else {
            Err(StoreError::Corrupt)
        }
    }

    /// Makes a file in `folder` and looks for it under its name in upper case: found means the file
    /// system ignores case, as macOS's does by default (ADR n5rb). The file is removed after.
    fn check_folder(&self, folder: &Path) -> Result<(), StoreError> {
        let name = format!(".poet-packs-case-{}", std::process::id());
        let probe = folder.join(&name);
        std::fs::write(&probe, b"").map_err(io)?;
        let other = std::fs::symlink_metadata(folder.join(name.to_uppercase()));
        std::fs::remove_file(&probe).map_err(io)?;
        match other {
            Ok(_) => Err(StoreError::FolderIgnoresCase),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io(e)),
        }
    }

    /// Maps and checks the pack's image, writes its tree into a folder beside `into`, checks that
    /// the tree's digest is the pack's, and renames it to `into` (ADR f4mr). A pack whose names differ only
    /// in case is written only into a folder that tells them apart (ADR n5rb). On a failure the
    /// folder beside `into` is removed, and `into` is never made.
    fn write_tree(&self, digest: &Digest, into: &Path) -> Result<(), StoreError> {
        let path = self.image_path(digest);
        if !path.is_file() {
            return Err(StoreError::NotFound);
        }
        match std::fs::symlink_metadata(into) {
            Ok(_) => return Err(StoreError::FolderExists),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
        let mapped = poet_vm_layer::MappedImage::open(&path).map_err(from_fs)?;
        let image = mapped.image();
        if image.digest() != *digest {
            return Err(StoreError::Corrupt);
        }
        let partial = tree::partial_of(into)?;
        if partial.exists() {
            // Left by an earlier process of this id that stopped partway.
            tree::remove(&partial);
        }
        std::fs::create_dir(&partial).map_err(io)?;
        let written = (|| {
            if tree::differs_only_in_case(&image)? {
                self.check_folder(&partial)?;
            }
            tree::write(&image, &partial)?;
            if tree::digest_of(&partial)? != *digest {
                // Either the file system did not keep an entry as it is, which the comparison
                // names, or the tree is the image's and its bytes are not those of its digest.
                tree::compare(&image, &partial)?;
                return Err(StoreError::Corrupt);
            }
            std::fs::rename(&partial, into).map_err(io)
        })();
        if written.is_err() {
            tree::remove(&partial);
        }
        written
    }
}

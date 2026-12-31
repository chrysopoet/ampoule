//! The lock beside a policy file: potion's lock, which pins each pack by kind, version,
//! architecture and potion's digest. poet-sandbox reads and writes the file; potion renders and parses
//! its text.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::core::{Lock, LockedPack, Pack, Plan};

use crate::PackError;

/// The lock of the policy file `policy`: the same path with the extension `lock`, so
/// `poet-sandbox.toml` has `poet-sandbox.lock` beside it.
pub fn lock_path(policy: &Path) -> PathBuf {
    policy.with_extension("lock")
}

/// The lock at `path`. No file is an empty lock.
pub fn read_lock(path: &Path) -> Result<Lock, PackError> {
    match fs::read(path) {
        Ok(bytes) => Lock::parse(&bytes).map_err(|cause| PackError::LockInvalid {
            path: path.to_path_buf(),
            cause,
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Lock::new()),
        Err(error) => Err(PackError::StoreFailed(error)),
    }
}

/// Puts `pack` in the lock at `path`, in place of a row of the same kind and architecture, and
/// writes the file whole: beside its place, then renamed over it, so an interruption leaves the old
/// lock or the new one.
pub fn add_to_lock(path: &Path, pack: &LockedPack) -> Result<(), PackError> {
    let old = read_lock(path)?;
    let as_pack = |p: &LockedPack| Pack {
        plan: Plan {
            kind: p.kind,
            version: p.version.clone(),
            arch: p.arch.clone(),
            program: vec![],
            hosts: vec![],
        },
        digest: p.digest,
    };
    let packs: Vec<Pack> = old
        .packs()
        .iter()
        .filter(|p| !(p.kind == pack.kind && p.arch == pack.arch))
        .chain([pack])
        .map(as_pack)
        .collect();
    let lock = Lock::of(&packs).map_err(|cause| PackError::LockInvalid {
        path: path.to_path_buf(),
        cause,
    })?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(PackError::StoreFailed)?;
    }
    let beside = path.with_extension("lock.tmp");
    fs::write(&beside, lock.render())
        .and_then(|()| fs::rename(&beside, path))
        .map_err(|error| {
            let _ = fs::remove_file(&beside);
            PackError::StoreFailed(error)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Kind;

    fn locked(kind: Kind, version: &str, byte: u8) -> LockedPack {
        LockedPack {
            kind,
            version: version.to_string(),
            arch: "aarch64".to_string(),
            digest: [byte; 32],
        }
    }

    #[test]
    fn no_file_is_an_empty_lock_and_a_row_is_added_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = lock_path(&dir.path().join("poet-sandbox.toml"));
        assert_eq!(path.file_name().unwrap(), "poet-sandbox.lock");
        assert!(read_lock(&path).unwrap().packs().is_empty());
        add_to_lock(&path, &locked(Kind::Node, "26.14.0", 1)).unwrap();
        add_to_lock(&path, &locked(Kind::Rust, "1.100.1", 2)).unwrap();
        add_to_lock(&path, &locked(Kind::Node, "26.15.0", 3)).unwrap();
        let lock = read_lock(&path).unwrap();
        assert_eq!(lock.packs().len(), 2);
        let node = lock.find(Kind::Node, "aarch64").unwrap();
        assert_eq!((node.version.as_str(), node.digest), ("26.15.0", [3; 32]));
        assert!(!path.with_extension("lock.tmp").exists());
    }

    #[test]
    fn a_lock_that_is_not_potions_is_refused_with_its_cause() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("poet-sandbox.lock");
        fs::write(&path, "tree node 26.14.0 aarch64 abc\n").unwrap();
        let error = read_lock(&path).unwrap_err();
        assert_eq!(error.code(), "toolchain_lock_invalid");
        assert!(matches!(
            error,
            PackError::LockInvalid {
                cause: crate::core::LockError::NotToml,
                ..
            }
        ));
    }
}

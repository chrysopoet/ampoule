//! Writing a kept pack's tree into a folder (ADR f4mr, decision 4): every entry of the image with
//! its bytes, target and mode, into a folder beside the one asked for, checked by its digest, then
//! renamed into place.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::core::StoreError;
use poet_vm_image::{Entry, Image, Kind};

use super::io;

/// A read of a checked image that fails: the image is damaged, so the pack is `Corrupt`.
fn corrupt(_: poet_vm_image::Error) -> StoreError {
    StoreError::Corrupt
}

/// The digest of the tree at `dir`, as `keep` would give it, with no image written.
pub(crate) fn digest_of(dir: &Path) -> Result<crate::core::Digest, StoreError> {
    poet_vm_image::build::digest(&poet_vm_layer::DirSource::new(dir)).map_err(|e| StoreError::Io {
        detail: e.to_string(),
    })
}

/// The folder beside `into` that the tree is written into first, then renamed to `into`.
pub(crate) fn partial_of(into: &Path) -> Result<PathBuf, StoreError> {
    let name = into.file_name().ok_or_else(|| StoreError::Io {
        detail: format!("{} names no folder", into.display()),
    })?;
    Ok(into.with_file_name(format!(
        ".{}.poet-packs-{}.partial",
        name.to_string_lossy(),
        std::process::id()
    )))
}

/// Whether some folder of the image holds two names that differ only in case (ADR n5rb).
pub(crate) fn differs_only_in_case(image: &Image<'_>) -> Result<bool, StoreError> {
    let mut folders = vec![image.root().map_err(corrupt)?];
    while let Some(folder) = folders.pop() {
        let mut seen = BTreeSet::new();
        for child in image.list(&folder).map_err(corrupt)? {
            let child = child.map_err(corrupt)?;
            if !seen.insert(String::from_utf8_lossy(child.name()).to_lowercase()) {
                return Ok(true);
            }
            if child.kind() == Kind::Folder {
                folders.push(child);
            }
        }
    }
    Ok(false)
}

/// Writes the whole tree of the image under `dir`, which exists and is empty, and gives `dir` the
/// mode of the image's root.
pub(crate) fn write(image: &Image<'_>, dir: &Path) -> Result<(), StoreError> {
    let root = image.root().map_err(corrupt)?;
    write_folder(image, &root, dir)?;
    os::set_mode(dir, root.mode())
}

/// Writes the entries of `folder` of the image under `dir`, which exists and is empty. A folder's
/// mode is set after its entries are written, so a folder without write permission is filled
/// first.
fn write_folder(image: &Image<'_>, folder: &Entry<'_>, dir: &Path) -> Result<(), StoreError> {
    for child in image.list(folder).map_err(corrupt)? {
        let child = child.map_err(corrupt)?;
        let path = dir.join(os::name(child.name()));
        // A name the folder already holds is another name of the pack that the file system took
        // as the same, such as the same letters in another Unicode normalisation.
        let made = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::AlreadyExists => StoreError::FolderCannotHold {
                path: String::from_utf8_lossy(child.path()).into_owned(),
            },
            _ => io(e),
        };
        match child.kind() {
            Kind::Folder => {
                std::fs::create_dir(&path).map_err(made)?;
                write_folder(image, &child, &path)?;
            }
            Kind::File => {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(made)?;
                file.write_all(image.content(&child).map_err(corrupt)?)
                    .map_err(io)?;
            }
            Kind::Symlink => {
                os::symlink(image.link_target(&child).map_err(corrupt)?, &path).map_err(made)?
            }
            // A FIFO or a socket node has no bytes a toolchain runs, and the store makes none.
            Kind::Fifo | Kind::Socket => {
                return Err(StoreError::FolderCannotHold {
                    path: String::from_utf8_lossy(child.path()).into_owned(),
                })
            }
        }
        if child.kind() != Kind::Symlink {
            os::set_mode(&path, child.mode())?;
        }
    }
    Ok(())
}

/// Finds the entry of the image that the tree under `dir` does not hold as it is, as
/// [`compare_folder`] does: run when the tree's digest is not the pack's, to name what differs.
pub(crate) fn compare(image: &Image<'_>, dir: &Path) -> Result<(), StoreError> {
    compare_folder(image, &image.root().map_err(corrupt)?, dir)
}

/// Checks that the tree under `dir` is the image's `folder`: the same names, and for each entry the
/// same kind, mode, size and target. Bytes are not compared: a file system writes them or fails.
fn compare_folder(image: &Image<'_>, folder: &Entry<'_>, dir: &Path) -> Result<(), StoreError> {
    let differs = |entry: &Entry<'_>| StoreError::FolderCannotHold {
        path: String::from_utf8_lossy(entry.path()).into_owned(),
    };
    let mut names = BTreeSet::new();
    for child in image.list(folder).map_err(corrupt)? {
        let child = child.map_err(corrupt)?;
        names.insert(os::name(child.name()));
        let path = dir.join(os::name(child.name()));
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(differs(&child)),
            Err(e) => return Err(io(e)),
        };
        let same_kind = match child.kind() {
            Kind::Folder => meta.file_type().is_dir(),
            Kind::File => meta.file_type().is_file() && meta.len() == child.size(),
            Kind::Symlink => meta.file_type().is_symlink(),
            Kind::Fifo | Kind::Socket => false,
        };
        if !same_kind {
            return Err(differs(&child));
        }
        match child.kind() {
            Kind::Symlink => {
                let target = std::fs::read_link(&path).map_err(io)?;
                if !os::same_target(&target, image.link_target(&child).map_err(corrupt)?) {
                    return Err(differs(&child));
                }
            }
            _ if !os::same_mode(&meta, child.mode()) => return Err(differs(&child)),
            Kind::Folder => compare_folder(image, &child, &path)?,
            Kind::File | Kind::Fifo | Kind::Socket => {}
        }
    }
    let mut found = BTreeSet::new();
    for entry in std::fs::read_dir(dir).map_err(io)? {
        found.insert(entry.map_err(io)?.file_name());
    }
    if found != names {
        return Err(differs(folder));
    }
    Ok(())
}

/// Removes a partial tree, folders without write permission included. Best effort: the caller
/// reports the failure that stopped the write, not this one.
pub(crate) fn remove(dir: &Path) {
    fn writable(dir: &Path) {
        let _ = os::set_mode(dir, 0o700);
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    writable(&entry.path());
                }
            }
        }
    }
    writable(dir);
    let _ = std::fs::remove_dir_all(dir);
}

/// What differs between systems: names, modes and symlinks, in one place (organisation
/// 0006-compatibility.md).
#[cfg(unix)]
mod os {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;

    use crate::core::StoreError;

    use super::io;

    /// A name in the image, as bytes, as the system's name.
    pub fn name(bytes: &[u8]) -> OsString {
        OsStr::from_bytes(bytes).to_os_string()
    }

    pub fn symlink(target: &[u8], path: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(OsStr::from_bytes(target), path)
    }

    pub fn same_target(found: &Path, target: &[u8]) -> bool {
        found.as_os_str().as_bytes() == target
    }

    pub fn set_mode(path: &Path, mode: u32) -> Result<(), StoreError> {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(io)
    }

    pub fn same_mode(meta: &std::fs::Metadata, mode: u32) -> bool {
        meta.mode() & 0o7777 == mode
    }
}

/// Windows holds no POSIX modes: only the owner's write bit is kept, as the read-only attribute, and
/// a mode reads back as carboy's walk gives it there (755 for a folder, 444 or 644 for a file), so
/// any other mode is one the folder cannot hold. Windows behaviour is not verified.
#[cfg(windows)]
mod os {
    use std::ffi::OsString;
    use std::path::Path;

    use crate::core::StoreError;

    use super::io;

    pub fn name(bytes: &[u8]) -> OsString {
        OsString::from(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn symlink(target: &[u8], path: &Path) -> std::io::Result<()> {
        std::os::windows::fs::symlink_file(String::from_utf8_lossy(target).as_ref(), path)
    }

    pub fn same_target(found: &Path, target: &[u8]) -> bool {
        found.to_string_lossy().as_bytes() == target
    }

    pub fn set_mode(path: &Path, mode: u32) -> Result<(), StoreError> {
        let mut permissions = std::fs::metadata(path).map_err(io)?.permissions();
        permissions.set_readonly(mode & 0o200 == 0);
        std::fs::set_permissions(path, permissions).map_err(io)
    }

    pub fn same_mode(meta: &std::fs::Metadata, mode: u32) -> bool {
        let read_back = if meta.is_dir() {
            0o755
        } else if meta.permissions().readonly() {
            0o444
        } else {
            0o644
        };
        read_back == mode
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A file system that kept a mode other than the pack's, or a name the pack does not hold, is
    /// found by the comparison, by the path of what differs.
    #[test]
    fn a_tree_the_file_system_changed_is_found_by_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("bin")).unwrap();
        std::fs::write(src.join("bin/tool"), b"t").unwrap();
        let image_path = dir.path().join("pack.img");
        poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(&src), &image_path).unwrap();
        let mapped = poet_vm_layer::MappedImage::open(&image_path).unwrap();
        let image = mapped.image();

        let out = dir.path().join("out");
        std::fs::create_dir(&out).unwrap();
        write(&image, &out).unwrap();
        assert_eq!(compare(&image, &out), Ok(()));

        std::fs::set_permissions(out.join("bin/tool"), std::fs::Permissions::from_mode(0o600))
            .unwrap();
        assert_eq!(
            compare(&image, &out),
            Err(StoreError::FolderCannotHold {
                path: "bin/tool".into()
            })
        );
        std::fs::set_permissions(out.join("bin/tool"), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        std::fs::write(out.join("bin/extra"), b"").unwrap();
        assert_eq!(
            compare(&image, &out),
            Err(StoreError::FolderCannotHold { path: "bin".into() })
        );
    }
}

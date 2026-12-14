//! The image adapter of ampoule: [`tree_digest`] computes the identity of a guest image
//! folder, and [`TreeImages`] implements the [`Images`] port with it, so a run refuses an image that
//! is not the one its policy names. The same function is the build's digest, through the
//! `ampoule-image-digest` binary, so the build and the check cannot disagree.
//!
//! The digest is version 1 of ampoule's tree digest: the SHA-256 of the line
//! `ampoule-tree-digest-1`, then one record for each entry under the folder, in the byte order of
//! its path relative to the folder (`/` between names):
//!
//! | Entry | Record |
//! |---|---|
//! | Folder | `d`, the path, a zero byte, the mode (4 bytes, big-endian) |
//! | File | `f`, the path, a zero byte, the mode, the size (8 bytes, big-endian), the file's SHA-256 |
//! | Link | `l`, the path, a zero byte, the target, a zero byte |
//!
//! The mode is the permission bits (`0o7777`). A link has none: Linux ignores it, and macOS sets it
//! from the umask. Owners and times are not counted. Any other kind of
//! entry (a device, a socket, a pipe) is refused, and so is a folder that cannot be read.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

mod fetch;
mod stamp;

pub use fetch::{fetch_image, Archive, Download, FetchError};
pub use stamp::{fingerprint, stamp_path, StampedImages};

use ampoule_sandbox::{Error, Images};
use sha2::{Digest, Sha256};

/// The first line of the hashed text, which names the version of the format.
const HEADER: &[u8] = b"ampoule-tree-digest-1\n";

/// The [`Images`] port on this machine's file system, which hashes the whole folder at every call.
/// [`StampedImages`] hashes it again only when it changed.
#[derive(Debug, Default, Clone, Copy)]
pub struct TreeImages;

impl Images for TreeImages {
    fn digest(&self, image: &Path) -> Result<String, Error> {
        tree_digest(image).map_err(|source| Error::SandboxUnavailable {
            missing: format!("a readable guest image at {}", image.display()),
            source,
        })
    }
}

/// The digest of the folder `root`, as 64 lowercase hex digits (format in the crate's documentation).
pub fn tree_digest(root: &Path) -> io::Result<String> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{} is not a folder", root.display()),
        ));
    }
    let mut entries = Vec::new();
    list(root, &[], &mut entries)?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let records = records_in_parallel(&entries)?;
    let mut hasher = Sha256::new();
    hasher.update(HEADER);
    for record in records {
        hasher.update(record);
    }
    Ok(hex(&hasher.finalize()))
}

/// The record of every entry, in the order of `entries`. The files are read and hashed by one
/// thread per processor, which is what makes a large image quick to check; the order of the
/// records, and so the digest, does not depend on which thread read what.
fn records_in_parallel(entries: &[(Vec<u8>, PathBuf)]) -> io::Result<Vec<Vec<u8>>> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let chunk = entries.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = entries
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|(relative, path)| record(relative, path))
                        .collect::<io::Result<Vec<Vec<u8>>>>()
                })
            })
            .collect();
        let mut records = Vec::with_capacity(entries.len());
        for worker in workers {
            let part = worker
                .join()
                .map_err(|_| io::Error::other("a thread that hashed the image panicked"))??;
            records.extend(part);
        }
        Ok(records)
    })
}

/// Adds every entry under `dir` to `entries`, as its relative path in bytes and its full path.
fn list(dir: &Path, prefix: &[u8], entries: &mut Vec<(Vec<u8>, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let mut relative = prefix.to_vec();
        if !relative.is_empty() {
            relative.push(b'/');
        }
        relative.extend_from_slice(&name_bytes(&entry.file_name())?);
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            list(&path, &relative, entries)?;
        }
        entries.push((relative, path));
    }
    Ok(())
}

/// The record of one entry.
fn record(relative: &[u8], path: &Path) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(relative.len() + 48);
    let meta = fs::symlink_metadata(path)?;
    let kind = meta.file_type();
    let tag = if kind.is_dir() {
        b'd'
    } else if kind.is_file() {
        b'f'
    } else if kind.is_symlink() {
        b'l'
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not a file, a folder or a link", path.display()),
        ));
    };
    out.push(tag);
    out.extend_from_slice(relative);
    out.push(0);
    if kind.is_symlink() {
        out.extend_from_slice(&name_bytes(fs::read_link(path)?.as_os_str())?);
        out.push(0);
        return Ok(out);
    }
    out.extend_from_slice(&mode(&meta)?.to_be_bytes());
    if kind.is_file() {
        out.extend_from_slice(&meta.len().to_be_bytes());
        out.extend_from_slice(&file_digest(path)?);
    }
    Ok(out)
}

/// The SHA-256 of a file's bytes.
fn file_digest(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

#[cfg(unix)]
fn mode(meta: &fs::Metadata) -> io::Result<u32> {
    use std::os::unix::fs::PermissionsExt;
    Ok(meta.permissions().mode() & 0o7777)
}

#[cfg(unix)]
fn name_bytes(name: &std::ffi::OsStr) -> io::Result<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Ok(name.as_bytes().to_vec())
}

/// A guest image is a Linux tree; Windows has no modes or byte names to hash it by.
#[cfg(not(unix))]
fn mode(_meta: &fs::Metadata) -> io::Result<u32> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(not(unix))]
fn name_bytes(_name: &std::ffi::OsStr) -> io::Result<Vec<u8>> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

//! The image adapter of ampoule: [`tree_digest`] computes the identity of a guest image
//! folder, and [`TreeImages`] implements the [`Images`] port with it, so a run refuses an image that
//! is not the one its policy names. The same function is the build's digest, through the
//! `ampoule-image-digest` binary, so the build and the check cannot disagree.
//!
//! The digest is carboy's root digest of the folder, worked out without writing an image: each
//! file's SHA-256, each symlink's target, and for each folder the kind, mode, name and digest of
//! every entry, from the folder up to its root. Owners and times are not counted. The format is
//! carboy's (its core's README). A pipe or a socket is counted as a node of its kind, as carboy's
//! image holds one; a device in the folder is refused, since an image holds none, and so is a path
//! that is not a folder.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::io;
use std::path::Path;

mod fetch;
mod stamp;

pub use fetch::{fetch_image, Archive, Download, FetchError};
pub use stamp::{fingerprint, stamp_path, StampedImages};

use ampoule_sandbox::{Error, Images};
#[cfg(unix)]
use carboy::build::{BuildError, Sink, SinkError, SourceErrorKind};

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

/// The digest of the folder `root`, as 64 lowercase hex digits: carboy's root digest of an image of
/// it (format in the crate's documentation). Unix only: a guest image is a Linux tree.
#[cfg(unix)]
pub fn tree_digest(root: &Path) -> io::Result<String> {
    if !std::fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{} is not a folder", root.display()),
        ));
    }
    let made =
        carboy::build::snapshot(&carboy_walk::DirSource::new(root), &Discard).map_err(io_error)?;
    if let Some(path) = made.skipped.first() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{} is a device, which an image does not hold",
                root.join(String::from_utf8_lossy(path).as_ref()).display()
            ),
        ));
    }
    Ok(hex(&made.digest))
}

/// A guest image is a Linux tree; Windows has no modes or byte names to hash it by.
#[cfg(not(unix))]
pub fn tree_digest(_root: &Path) -> io::Result<String> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(unix)]
/// Where the image of a digest goes: nowhere. Only its root digest, and what it left out, are
/// wanted.
struct Discard;

#[cfg(unix)]
impl Sink for Discard {
    fn set_len(&self, _: u64) -> Result<(), SinkError> {
        Ok(())
    }

    fn write_at(&self, _: u64, _: &[u8]) -> Result<(), SinkError> {
        Ok(())
    }
}

#[cfg(unix)]
/// carboy's failure as the system's, with the kind a caller acts on.
fn io_error(error: BuildError) -> io::Error {
    let kind = match &error {
        BuildError::Source { error, .. } => match error.kind {
            SourceErrorKind::NotFound => io::ErrorKind::NotFound,
            SourceErrorKind::Denied => io::ErrorKind::PermissionDenied,
            SourceErrorKind::UnsupportedName | SourceErrorKind::Io => io::ErrorKind::Other,
        },
        BuildError::BadName { .. } | BuildError::TooLarge => io::ErrorKind::InvalidData,
        BuildError::Changed { .. } => io::ErrorKind::Interrupted,
        BuildError::Sink(_)
        | BuildError::PreviousDamaged
        | BuildError::SharedNotWhole { .. }
        | BuildError::SharedMismatch { .. } => io::ErrorKind::Other,
    };
    io::Error::new(kind, error)
}

#[cfg(unix)]
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

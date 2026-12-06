//! The port that writes a folder as a read-only disk image (ADR 0043, ADR 0044).

use std::path::Path;

use crate::Error;

/// What writing a disk image produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskImage {
    /// The size of the image file, in bytes.
    pub bytes: u64,
    /// The SHA-256 of the image file, as 64 lowercase hex digits: what the guest will read.
    pub digest: String,
    /// How many entries of the folder the image does not hold: sockets, devices and pipes. A name
    /// that is not UTF-8 is not skipped but refused, so nothing is left out unseen.
    pub skipped: u64,
}

/// Writes a folder as a read-only disk image. An implementation writes the same bytes for the same
/// folder, keeps files, folders and symlinks with their permission bits, and leaves out owners and
/// times. Contract tests of `ampoule-testkit` hold each implementation to this.
pub trait DiskWriter: Sync {
    /// Writes the folder `source` as the image file `image`, which is replaced if it exists. On
    /// failure nothing is left at `image`. A name in the folder that is not UTF-8 is
    /// [`Error::GrantEntryUnsupported`] (with an empty grant, which the caller fills in); a failure
    /// of the disk is [`Error::GrantImageFailed`].
    fn write(&self, source: &Path, image: &Path) -> Result<DiskImage, Error>;
}

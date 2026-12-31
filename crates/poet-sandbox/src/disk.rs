//! The port that writes a folder as a read-only disk image, as a toolchain pack is kept.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::Error;

/// What writing a disk produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskImage {
    /// The size of the image file, in bytes.
    pub bytes: u64,
    /// The SHA-256 of the image file, as 64 lowercase hex digits: what the guest will read.
    pub digest: String,
    /// The size of the sidecar, in bytes.
    pub sidecar_bytes: u64,
    /// The SHA-256 of the sidecar, as 64 lowercase hex digits. The sidecar is a function of the
    /// image, so `digest` names the disk; this one lets a kept disk's sidecar be checked.
    pub sidecar_digest: String,
    /// How many entries of the folder the image does not hold: devices. A name
    /// that is not UTF-8 is not skipped but refused, so nothing is left out unseen.
    pub skipped: u64,
}

/// The sidecar of the disk whose image is `image`: an EROFS file with the image as its extra
/// device. It is beside the image, under the image's name with `.sidecar` added.
pub fn sidecar_path(image: &Path) -> PathBuf {
    let mut name = image.file_name().unwrap_or_default().to_os_string();
    name.push(".sidecar");
    image.with_file_name(name)
}

/// Writes a folder as a read-only disk: an image file of the folder, and its sidecar at
/// [`sidecar_path`]. An implementation writes the same bytes for the same folder, keeps files,
/// folders and symlinks with their permission bits, and leaves out owners and times. Contract tests
/// of `poet-sandbox-testkit` hold each implementation to this.
pub trait DiskWriter: Sync {
    /// Writes the folder `source` as the image file `image` and its sidecar at
    /// [`sidecar_path`]`(image)`, each replaced if it exists. On failure nothing is left at either
    /// path. A name in the folder that is not UTF-8 is
    /// [`Error::GrantEntryUnsupported`] (with an empty grant, which the caller fills in); a failure
    /// of the disk is [`Error::GrantImageFailed`].
    ///
    /// `cancel` is the flag an interruption sets (Ctrl-C, SIGTERM). A writer checks it between
    /// entries and while it writes; once it is set the write stops, returns [`Error::Interrupted`]
    /// and leaves nothing at either path.
    fn write(&self, source: &Path, image: &Path, cancel: &AtomicBool) -> Result<DiskImage, Error>;

    /// What writes the disk, with its version: one line of text, never empty, that changes
    /// whenever the bytes written for a folder change (a new format, a new layout). A disk kept on
    /// the machine is kept with it, and one kept by another producer is written again.
    fn producer(&self) -> String;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidecar_is_beside_the_image_under_its_name() {
        assert_eq!(
            sidecar_path(Path::new("/store/abc/pack.img")),
            Path::new("/store/abc/pack.img.sidecar")
        );
    }
}

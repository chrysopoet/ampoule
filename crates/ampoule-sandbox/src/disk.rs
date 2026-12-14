//! The port that writes a folder as a read-only disk, and the rule that chooses, for a read-only
//! grant, between a disk and a virtio-fs share.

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
    /// How many entries of the folder the image does not hold: sockets, devices and pipes. A name
    /// that is not UTF-8 is not skipped but refused, so nothing is left out unseen.
    pub skipped: u64,
}

/// What a folder holds, as far as the choice between a share and a disk needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderStats {
    /// The number of regular files, at any depth. Symlinks, folders and special files are not counted.
    pub files: u64,
    /// Their sizes together, in bytes.
    pub bytes: u64,
}

/// A read-only grant is given as a disk only when its folder holds at least this many files
/// (a disk saves time for each file the guest touches, and a folder of a few files does not
/// save what its image costs).
pub const DISK_MIN_FILES: u64 = 1000;

/// A read-only grant is given as a disk only when its files average less than this many bytes
/// (256 KiB): the image costs about a second for each GiB it holds, and the saving is in file
/// operations, so a folder of large files costs more to write than it saves. Measured: the vendored
/// crates (about 22 KiB a file) run 27% faster as a disk; one file of 2 GiB gains nothing; 10,000
/// files of 400 KiB read 3.3 s faster and take 4.7 s to write.
pub const DISK_MAX_AVERAGE_FILE_BYTES: u64 = 256 * 1024;

impl FolderStats {
    /// Whether a read-only grant of this folder is given as a disk: at least
    /// [`DISK_MIN_FILES`] files, averaging less than [`DISK_MAX_AVERAGE_FILE_BYTES`].
    pub fn prefers_disk(&self) -> bool {
        self.files >= DISK_MIN_FILES && self.bytes / self.files < DISK_MAX_AVERAGE_FILE_BYTES
    }
}

/// The sidecar of the disk whose image is `image`: the file the guest mounts, with the image as its
/// extra device. It is beside the image, under the image's name with `.sidecar` added.
pub fn sidecar_path(image: &Path) -> PathBuf {
    let mut name = image.file_name().unwrap_or_default().to_os_string();
    name.push(".sidecar");
    image.with_file_name(name)
}

/// Writes a folder as a read-only disk: an image file of the folder, and the sidecar the guest
/// mounts with the image as its extra device, at [`sidecar_path`]. An implementation writes the
/// same bytes for the same folder, keeps files, folders and symlinks with their permission bits, and
/// leaves out owners and times. Contract tests of `ampoule-testkit` hold each implementation to this.
pub trait DiskWriter: Sync {
    /// Counts the files of `folder` and their sizes, for the choice of [`FolderStats::prefers_disk`].
    /// A folder that cannot be read is [`Error::GrantImageFailed`]. The writer measures and the core
    /// decides.
    fn measure(&self, folder: &Path) -> Result<FolderStats, Error>;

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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(files: u64, bytes: u64) -> FolderStats {
        FolderStats { files, bytes }
    }

    #[test]
    fn many_small_files_are_a_disk_and_few_or_large_files_are_a_share() {
        // The vendored crates of the measurements: 14,138 files, 314 MB.
        assert!(stats(14_138, 314_000_000).prefers_disk());
        // One file of 2 GiB.
        assert!(!stats(1, 2 << 30).prefers_disk());
        // A folder of a few small files: nothing to save.
        assert!(!stats(999, 999 * 1024).prefers_disk());
        assert!(stats(1000, 1000 * 1024).prefers_disk());
        // 10,000 files of 400 KiB: more bytes per file than the rule allows.
        assert!(!stats(10_000, 10_000 * 400 * 1024).prefers_disk());
    }

    #[test]
    fn the_sidecar_is_beside_the_image_under_its_name() {
        assert_eq!(
            sidecar_path(Path::new("/store/abc/pack.img")),
            Path::new("/store/abc/pack.img.sidecar")
        );
    }

    #[test]
    fn the_average_must_be_under_the_limit_and_an_empty_folder_is_a_share() {
        let limit = DISK_MAX_AVERAGE_FILE_BYTES;
        assert!(stats(1000, 1000 * (limit - 1)).prefers_disk());
        assert!(!stats(1000, 1000 * limit).prefers_disk());
        assert!(!stats(0, 0).prefers_disk(), "no division by zero");
    }
}

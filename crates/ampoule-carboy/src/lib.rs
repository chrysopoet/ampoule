//! The disk adapter of ampoule: [`CarboyWriter`] implements the [`DiskWriter`] port with carboy. It
//! writes a folder as a carboy image (`carboy-fs`'s snapshot of `carboy-walk`'s walk) and the image's
//! EROFS sidecar (`carboy-erofs`), which a Linux guest kernel mounts with the image as its extra
//! device.
//!
//! The walk is carboy's, seen through [`GrantSource`]: it keeps files, folders and symlinks with
//! their permission bits, gives every entry no time and no host inode (so the same contents give the
//! same bytes), leaves
//! out sockets, devices and pipes (counted in [`DiskImage::skipped`]), and refuses a name or a
//! symlink's target that is not UTF-8, which Windows cannot name, so the rule is the same on every
//! system. Owners are not in a carboy image. A hard-linked file is a file under each of its names.
//!
//! Both files are written in a folder of their own beside the image, readable by its owner only,
//! and renamed into place, so a failure leaves nothing at either path.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use ampoule_sandbox::{sidecar_path, DiskImage, DiskWriter, Error, FolderStats};
use carboy::build::{Source, SourceEntry, SourceError, SourceErrorKind, SourceFile};
use carboy_walk::DirSource;
use sha2::{Digest, Sha256};

/// The [`DiskWriter`] port on carboy: a carboy image of the folder and its EROFS sidecar.
#[derive(Debug, Default, Clone, Copy)]
pub struct CarboyWriter;

/// A folder as the source of a disk: carboy's walk, with the rules of the port on top. It stops
/// with an error once `cancel` is set, gives every entry no time and no inode, counts what an image does not
/// hold, and refuses a name that is not UTF-8, keeping the first such path.
struct GrantSource<'a> {
    walk: DirSource,
    cancel: &'a AtomicBool,
    skipped: AtomicU64,
    refused: Mutex<Option<Vec<u8>>>,
}

impl GrantSource<'_> {
    fn stop_if_cancelled(&self) -> Result<(), SourceError> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(SourceError {
                kind: SourceErrorKind::Io,
                detail: "the write was cancelled".to_string(),
            });
        }
        Ok(())
    }

    /// Refuses `path` when `bytes` is not UTF-8, and keeps the path for the error.
    fn require_utf8(&self, bytes: &[u8], path: Vec<u8>) -> Result<(), SourceError> {
        if std::str::from_utf8(bytes).is_ok() {
            return Ok(());
        }
        let mut refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        refused.get_or_insert(path);
        Err(SourceError {
            kind: SourceErrorKind::Io,
            detail: "a name that is not UTF-8".to_string(),
        })
    }
}

fn join(folder: &[u8], name: &[u8]) -> Vec<u8> {
    if folder.is_empty() {
        return name.to_vec();
    }
    let mut path = folder.to_vec();
    path.push(b'/');
    path.extend_from_slice(name);
    path
}

impl Source for GrantSource<'_> {
    fn list(&self, path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        self.stop_if_cancelled()?;
        let mut kept = vec![];
        for mut entry in self.walk.list(path)? {
            self.require_utf8(&entry.name, join(path, &entry.name))?;
            if entry.kind.is_none() {
                self.skipped.fetch_add(1, Ordering::Relaxed);
            }
            entry.modified = (0, 0);
            entry.changed = (0, 0);
            entry.inode = 0;
            kept.push(entry);
        }
        Ok(kept)
    }

    fn open(&self, path: &[u8]) -> Result<Box<dyn SourceFile + '_>, SourceError> {
        self.stop_if_cancelled()?;
        self.walk.open(path)
    }

    fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, SourceError> {
        self.stop_if_cancelled()?;
        let target = self.walk.read_link(path)?;
        self.require_utf8(&target, path.to_vec())?;
        Ok(target)
    }
}

/// A path of the folder, as bytes, as the path the error names.
fn entry_path(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// The folder both files are written in before they are renamed: beside the image, so the rename
/// does not leave the file system, and readable by its owner only, since it holds a copy of a
/// granted folder.
fn private_folder(image: &Path) -> io::Result<PathBuf> {
    let name = image
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = image.with_file_name(format!(".{name}.{}.part", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&folder)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(&folder)?;
    Ok(folder)
}

/// Makes `path` readable by its owner only, where the system has permission bits.
fn make_private(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The SHA-256 of the file, as 64 lowercase hex digits, and its length.
fn sha256_of(path: &Path) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut length = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        length += n as u64;
        hasher.update(&buffer[..n]);
    }
    let hex = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, length))
}

/// Adds the files under `dir` to `stats`: regular files and their sizes, links not followed.
fn count(dir: &Path, stats: &mut FolderStats) -> io::Result<()> {
    for child in fs::read_dir(dir)? {
        let child = child?;
        let meta = fs::symlink_metadata(child.path())?;
        if meta.is_dir() {
            count(&child.path(), stats)?;
        } else if meta.is_file() {
            stats.files += 1;
            stats.bytes += meta.len();
        }
    }
    Ok(())
}

fn failed(error: impl std::fmt::Display) -> Error {
    Error::GrantImageFailed(io::Error::other(error.to_string()))
}

impl CarboyWriter {
    /// Writes the image and the sidecar in `folder`, and gives what was written.
    fn write_in(&self, source: &GrantSource, folder: &Path) -> Result<(PathBuf, PathBuf), Error> {
        let image = folder.join("image");
        let sidecar = folder.join("sidecar");
        if let Err(error) = carboy_fs::snapshot(source, &image) {
            if self::cancelled(source.cancel) {
                return Err(Error::Interrupted);
            }
            let refused = source.refused.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(path) = refused.as_ref() {
                return Err(Error::GrantEntryUnsupported {
                    grant: String::new(),
                    entry: entry_path(path),
                });
            }
            return Err(failed(error));
        }
        if self::cancelled(source.cancel) {
            return Err(Error::Interrupted);
        }
        // The image was written a moment ago in a folder only its owner reads: its tables are
        // checked, and its data is not hashed again.
        let mapped = carboy_fs::MappedImage::open_unchecked(&image).map_err(failed)?;
        carboy_erofs::write_sidecar(&mapped.image(), &sidecar).map_err(failed)?;
        Ok((image, sidecar))
    }
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::SeqCst)
}

impl DiskWriter for CarboyWriter {
    fn measure(&self, folder: &Path) -> Result<FolderStats, Error> {
        let mut stats = FolderStats { files: 0, bytes: 0 };
        count(folder, &mut stats).map_err(Error::GrantImageFailed)?;
        Ok(stats)
    }

    fn write(&self, source: &Path, image: &Path, cancel: &AtomicBool) -> Result<DiskImage, Error> {
        if cancelled(cancel) {
            return Err(Error::Interrupted);
        }
        let meta = fs::symlink_metadata(source).map_err(Error::GrantImageFailed)?;
        if !meta.is_dir() {
            return Err(Error::GrantImageFailed(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", source.display()),
            )));
        }
        let folder = private_folder(image).map_err(Error::GrantImageFailed)?;
        let grant = GrantSource {
            walk: DirSource::new(source),
            cancel,
            skipped: AtomicU64::new(0),
            refused: Mutex::new(None),
        };
        let sidecar = sidecar_path(image);
        let result = self.write_in(&grant, &folder).and_then(|(written, side)| {
            (|| -> io::Result<DiskImage> {
                make_private(&written)?;
                make_private(&side)?;
                let (digest, bytes) = sha256_of(&written)?;
                let (sidecar_digest, sidecar_bytes) = sha256_of(&side)?;
                fs::rename(&written, image)?;
                if let Err(error) = fs::rename(&side, &sidecar) {
                    let _ = fs::remove_file(image);
                    return Err(error);
                }
                Ok(DiskImage {
                    bytes,
                    digest,
                    sidecar_bytes,
                    sidecar_digest,
                    skipped: grant.skipped.load(Ordering::Relaxed),
                })
            })()
            .map_err(Error::GrantImageFailed)
        });
        let _ = fs::remove_dir_all(&folder);
        result
    }
}

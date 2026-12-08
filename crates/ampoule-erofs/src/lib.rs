//! The disk image adapter of ampoule (ADR 0037): [`ErofsWriter`] implements the [`DiskWriter`] port
//! with the library of `rust-fs-erofs`, which writes an uncompressed erofs image.
//!
//! The walk over the folder is this crate's own: it keeps files, folders and symlinks with their
//! permission bits, makes every entry owned by root with no times (so the same folder gives the same
//! bytes), copies a hard-linked file under each of its names, leaves out sockets, devices and pipes
//! (counted in [`DiskImage::skipped`]), and refuses a name that is not UTF-8, which an image of this
//! kind cannot hold. The image is written beside its final name and renamed into place, so a failure
//! leaves nothing at the image's path.
//!
//! The library brings about twenty crates, among them decompressors that an uncompressed writer does
//! not use and its features cannot switch off; they are in this crate and in nothing that does not
//! write an image (ADR 0037).

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ampoule_sandbox::{DiskImage, DiskWriter, Error, FolderStats};
use fs_erofs::mkfs::{build_image_to, BuildOptions, Content, Node, NodeMeta};
use sha2::{Digest, Sha256};

/// The block size of the images, as a power of two: 4096 bytes, the page size of the guest.
const BLOCK_BITS: u8 = 12;

/// The file-type bits of a mode, which the image's inodes carry with the permission bits.
const S_IFDIR: u16 = 0o040_000;
const S_IFREG: u16 = 0o100_000;
const S_IFLNK: u16 = 0o120_000;

/// The [`DiskWriter`] port on `rust-fs-erofs`: writes a folder as an uncompressed erofs image.
#[derive(Debug, Default, Clone, Copy)]
pub struct ErofsWriter;

/// An entry of the folder as the image holds it, or why it is not held. Once `cancel` is set, the
/// walk stops with [`Error::Interrupted`] (ADR 0056).
fn entry(
    root: &Path,
    path: &Path,
    skipped: &mut u64,
    cancel: &AtomicBool,
) -> Result<Option<Node<'static>>, Error> {
    if cancel.load(Ordering::SeqCst) {
        return Err(Error::Interrupted);
    }
    let failed = Error::GrantImageFailed;
    let meta = fs::symlink_metadata(path).map_err(failed)?;
    let kind = meta.file_type();
    let mode = mode_of(&meta);
    let none = NodeMeta::default();
    if kind.is_symlink() {
        let target = fs::read_link(path).map_err(Error::GrantImageFailed)?;
        let target = target
            .to_str()
            .ok_or_else(|| unsupported(root, path))?
            .to_string();
        return Ok(Some(Node::Symlink {
            mode: S_IFLNK | 0o777,
            target,
            meta: none,
            xattrs: vec![],
        }));
    }
    if kind.is_dir() {
        let mut entries = BTreeMap::new();
        for child in fs::read_dir(path).map_err(Error::GrantImageFailed)? {
            let child = child.map_err(Error::GrantImageFailed)?;
            let name = child
                .file_name()
                .to_str()
                .ok_or_else(|| unsupported(root, &child.path()))?
                .to_string();
            if let Some(node) = entry(root, &child.path(), skipped, cancel)? {
                entries.insert(name, node);
            }
        }
        return Ok(Some(Node::Dir {
            mode: S_IFDIR | mode,
            entries,
            meta: none,
            xattrs: vec![],
        }));
    }
    if kind.is_file() {
        let file = path.to_path_buf();
        return Ok(Some(Node::StreamedFile {
            mode: S_IFREG | mode,
            content: Content::new(meta.len(), move || File::open(file)),
            meta: none,
            xattrs: vec![],
        }));
    }
    *skipped += 1;
    Ok(None)
}

/// The permission bits of an entry. Windows has none to give, so a folder is 0755, an entry that is
/// read-only 0444 and any other file 0644.
#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u16 {
    use std::os::unix::fs::PermissionsExt;
    (meta.permissions().mode() & 0o7777) as u16
}

#[cfg(not(unix))]
fn mode_of(meta: &fs::Metadata) -> u16 {
    if meta.is_dir() {
        0o755
    } else if meta.permissions().readonly() {
        0o444
    } else {
        0o644
    }
}

/// Creates the file the image is written to, readable by its owner only where the system has
/// permission bits: it holds a copy of a granted folder.
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// The error for an entry whose name is not UTF-8, naming it relative to the folder.
fn unsupported(root: &Path, path: &Path) -> Error {
    Error::GrantEntryUnsupported {
        grant: String::new(),
        entry: path.strip_prefix(root).unwrap_or(path).to_path_buf(),
    }
}

/// The path the image is written to before it is renamed: beside it, so the rename does not leave the
/// file system.
fn part_path(image: &Path) -> PathBuf {
    let name = image
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    image.with_file_name(format!(".{name}.part"))
}

/// The SHA-256 of the file, as 64 lowercase hex digits.
fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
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

/// The image's file, which stops writing once `cancel` is set: the library writes an image in one
/// call, so the flag is checked on each write (ADR 0056).
struct Cancellable<'a, W> {
    inner: &'a mut W,
    cancel: &'a AtomicBool,
}

impl<W: Write> Write for Cancellable<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::SeqCst) {
            // Not `ErrorKind::Interrupted`: `write_all` retries that kind, and would never stop.
            return Err(io::Error::other("the write was cancelled"));
        }
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for Cancellable<'_, W> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

impl DiskWriter for ErofsWriter {
    fn measure(&self, folder: &Path) -> Result<FolderStats, Error> {
        let mut stats = FolderStats { files: 0, bytes: 0 };
        count(folder, &mut stats).map_err(Error::GrantImageFailed)?;
        Ok(stats)
    }

    fn write(&self, source: &Path, image: &Path, cancel: &AtomicBool) -> Result<DiskImage, Error> {
        let mut skipped = 0;
        let meta = fs::symlink_metadata(source).map_err(Error::GrantImageFailed)?;
        if !meta.is_dir() {
            return Err(Error::GrantImageFailed(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", source.display()),
            )));
        }
        let root = entry(source, source, &mut skipped, cancel)?.ok_or_else(|| {
            Error::GrantImageFailed(io::Error::other("the folder is not a folder"))
        })?;
        let part = part_path(image);
        let written = (|| -> io::Result<()> {
            let mut out = create_private(&part)?;
            let mut sink = Cancellable {
                inner: &mut out,
                cancel,
            };
            build_image_to(root, BLOCK_BITS, BuildOptions::default(), &mut sink)
                .map_err(|error| io::Error::other(error.to_string()))?;
            out.sync_all()
        })();
        if let Err(error) = written {
            let _ = fs::remove_file(&part);
            if cancel.load(Ordering::SeqCst) {
                return Err(Error::Interrupted);
            }
            return Err(Error::GrantImageFailed(error));
        }
        if cancel.load(Ordering::SeqCst) {
            let _ = fs::remove_file(&part);
            return Err(Error::Interrupted);
        }
        let finished = (|| -> io::Result<DiskImage> {
            let digest = sha256_of(&part)?;
            let bytes = fs::metadata(&part)?.len();
            fs::rename(&part, image)?;
            Ok(DiskImage {
                bytes,
                digest,
                skipped,
            })
        })();
        finished.map_err(|error| {
            let _ = fs::remove_file(&part);
            Error::GrantImageFailed(error)
        })
    }
}

#[cfg(test)]
mod cancel_tests {
    use super::*;

    #[test]
    fn a_write_stops_once_the_flag_is_set_and_writes_nothing_more() {
        let flag = AtomicBool::new(false);
        let mut sink = io::Cursor::new(Vec::new());
        {
            let mut cancellable = Cancellable {
                inner: &mut sink,
                cancel: &flag,
            };
            assert_eq!(cancellable.write(b"abcd").unwrap(), 4);
            flag.store(true, Ordering::SeqCst);
            assert!(cancellable.write(b"efgh").is_err());
        }
        assert_eq!(sink.into_inner(), b"abcd");
    }
}

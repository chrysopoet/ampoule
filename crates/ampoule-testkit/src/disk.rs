//! A fake disk writer: it writes a listing of the folder and a sidecar naming the listing's digest,
//! the same bytes for the same folder, or fails on demand.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ampoule_sandbox::{sidecar_path, DiskImage, DiskWriter, Error, FolderStats};
use sha2::{Digest, Sha256};

/// A [`DiskWriter`] whose "image" is a text listing of the folder: each entry's path, kind, mode and,
/// for a file, its size and SHA-256. Its sidecar is one line naming the listing's SHA-256, so it is a
/// function of the image as a real sidecar is. Both are the same for the same folder, so it passes
/// the contract; they are not a file system and no guest can mount them.
#[derive(Debug, Clone, Default)]
pub struct FakeDiskWriter {
    /// Writing fails as a full disk does, with [`Error::GrantImageFailed`].
    pub disk_full: bool,
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn mode_of(_meta: &fs::Metadata) -> u32 {
    0o644
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether an entry is a pipe or a socket, which an image keeps as a node.
#[cfg(unix)]
fn is_node(kind: &fs::FileType) -> bool {
    use std::os::unix::fs::FileTypeExt;
    kind.is_fifo() || kind.is_socket()
}

/// No system other than Unix lists a pipe or a socket in a folder.
#[cfg(not(unix))]
fn is_node(_kind: &fs::FileType) -> bool {
    false
}

fn list(
    root: &Path,
    dir: &Path,
    lines: &mut Vec<String>,
    skipped: &mut u64,
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let io = Error::GrantImageFailed;
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(io)?
        .collect::<Result<_, _>>()
        .map_err(Error::GrantImageFailed)?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if cancel.load(Ordering::SeqCst) {
            return Err(Error::Interrupted);
        }
        let path = entry.path();
        let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        if relative.to_str().is_none() {
            return Err(Error::GrantEntryUnsupported {
                grant: String::new(),
                entry: relative,
            });
        }
        let meta = fs::symlink_metadata(&path).map_err(Error::GrantImageFailed)?;
        let kind = meta.file_type();
        let mode = mode_of(&meta);
        let name = relative.display();
        if kind.is_symlink() {
            let target = fs::read_link(&path).map_err(Error::GrantImageFailed)?;
            lines.push(format!("l {name} {mode:o} {}", target.display()));
        } else if kind.is_dir() {
            lines.push(format!("d {name} {mode:o}"));
            list(root, &path, lines, skipped, cancel)?;
        } else if kind.is_file() {
            let bytes = fs::read(&path).map_err(Error::GrantImageFailed)?;
            lines.push(format!(
                "f {name} {mode:o} {} {}",
                bytes.len(),
                sha256_hex(&bytes)
            ));
        } else if is_node(&kind) {
            // A pipe or a socket is a node of its kind, as carboy's image keeps one.
            lines.push(format!("n {name} {mode:o}"));
        } else {
            *skipped += 1;
        }
    }
    Ok(())
}

impl DiskWriter for FakeDiskWriter {
    fn measure(&self, folder: &Path) -> Result<FolderStats, Error> {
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
        let mut stats = FolderStats { files: 0, bytes: 0 };
        count(folder, &mut stats).map_err(Error::GrantImageFailed)?;
        Ok(stats)
    }

    fn write(&self, source: &Path, image: &Path, cancel: &AtomicBool) -> Result<DiskImage, Error> {
        if self.disk_full {
            return Err(Error::GrantImageFailed(io::Error::other("no space left")));
        }
        let mut lines = vec![];
        let mut skipped = 0;
        list(source, source, &mut lines, &mut skipped, cancel)?;
        let text = lines.join("\n") + "\n";
        let digest = sha256_hex(text.as_bytes());
        let side = format!("sidecar of {digest}\n");
        let temp: PathBuf = image.with_extension("part");
        let side_temp: PathBuf = image.with_extension("sidecar-part");
        let private = |path: &Path, bytes: &[u8]| {
            use std::io::Write;
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .open(path)
                .and_then(|mut file| file.write_all(bytes))
        };
        let clean = || {
            let _ = fs::remove_file(&temp);
            let _ = fs::remove_file(&side_temp);
        };
        if let Err(error) =
            private(&temp, text.as_bytes()).and_then(|()| private(&side_temp, side.as_bytes()))
        {
            clean();
            return Err(Error::GrantImageFailed(error));
        }
        if cancel.load(Ordering::SeqCst) {
            clean();
            return Err(Error::Interrupted);
        }
        let sidecar = sidecar_path(image);
        let placed = fs::rename(&temp, image).and_then(|()| {
            fs::rename(&side_temp, &sidecar).inspect_err(|_| {
                let _ = fs::remove_file(image);
            })
        });
        placed.map_err(|source| {
            clean();
            Error::GrantImageFailed(source)
        })?;
        Ok(DiskImage {
            bytes: text.len() as u64,
            digest,
            sidecar_bytes: side.len() as u64,
            sidecar_digest: sha256_hex(side.as_bytes()),
            skipped,
        })
    }
}

//! A fake disk writer: it writes a listing of the folder, the same bytes for the same folder, or
//! fails on demand.

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{DiskImage, DiskWriter, Error};
use sha2::{Digest, Sha256};

/// A [`DiskWriter`] whose "image" is a text listing of the folder: each entry's path, kind, mode and,
/// for a file, its size and SHA-256. The listing is the same for the same folder, so it passes the
/// contract; it is not a file system and no guest can mount it.
#[derive(Debug, Clone, Default)]
pub struct FakeDiskWriter {
    /// Writing fails as a full disk does, with [`Error::GrantImageFailed`].
    pub disk_full: bool,
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn list(root: &Path, dir: &Path, lines: &mut Vec<String>, skipped: &mut u64) -> Result<(), Error> {
    let io = Error::GrantImageFailed;
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(io)?
        .collect::<Result<_, _>>()
        .map_err(Error::GrantImageFailed)?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        if std::str::from_utf8(relative.as_os_str().as_bytes()).is_err() {
            return Err(Error::GrantEntryUnsupported {
                grant: String::new(),
                entry: relative,
            });
        }
        let meta = fs::symlink_metadata(&path).map_err(Error::GrantImageFailed)?;
        let kind = meta.file_type();
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o7777;
        let name = relative.display();
        if kind.is_symlink() {
            let target = fs::read_link(&path).map_err(Error::GrantImageFailed)?;
            lines.push(format!("l {name} {mode:o} {}", target.display()));
        } else if kind.is_dir() {
            lines.push(format!("d {name} {mode:o}"));
            list(root, &path, lines, skipped)?;
        } else if kind.is_file() {
            let bytes = fs::read(&path).map_err(Error::GrantImageFailed)?;
            lines.push(format!(
                "f {name} {mode:o} {} {}",
                bytes.len(),
                sha256_hex(&bytes)
            ));
        } else {
            *skipped += 1;
        }
    }
    Ok(())
}

impl DiskWriter for FakeDiskWriter {
    fn write(&self, source: &Path, image: &Path) -> Result<DiskImage, Error> {
        if self.disk_full {
            return Err(Error::GrantImageFailed(io::Error::other("no space left")));
        }
        let mut lines = vec![];
        let mut skipped = 0;
        list(source, source, &mut lines, &mut skipped)?;
        let text = lines.join("\n") + "\n";
        let temp: PathBuf = image.with_extension("part");
        fs::write(&temp, text.as_bytes()).map_err(Error::GrantImageFailed)?;
        fs::rename(&temp, image).map_err(|source| {
            let _ = fs::remove_file(&temp);
            Error::GrantImageFailed(source)
        })?;
        Ok(DiskImage {
            bytes: text.len() as u64,
            digest: sha256_hex(text.as_bytes()),
            skipped,
        })
    }
}

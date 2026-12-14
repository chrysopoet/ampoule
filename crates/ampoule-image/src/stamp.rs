//! The stamp of a checked image: what an image folder looked like when its digest was last
//! computed, so the next check reads metadata only while nothing has changed.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Error, Images};

use crate::tree_digest;

/// The first line of a stamp file, which names its format. Version 2 holds carboy's digest; a stamp
/// of version 1, which holds the tree digest before it, is not believed.
const STAMP_HEADER: &str = "ampoule-image-stamp-2";

/// The [`Images`] port with a stamp: the digest is computed in full the first time, and again only
/// when the folder's [`fingerprint`] is not the one its stamp records. The stamp is a file beside the
/// folder (`rootfs` has `rootfs.checked`), written only when the folder did not change while it was
/// hashed. A stamp that cannot be written is not an error: the next check hashes again.
#[derive(Debug, Default, Clone, Copy)]
pub struct StampedImages;

impl Images for StampedImages {
    fn digest(&self, image: &Path) -> Result<String, Error> {
        let unreadable = |source| Error::SandboxUnavailable {
            missing: format!("a readable guest image at {}", image.display()),
            source,
        };
        let before = fingerprint(image).map_err(unreadable)?;
        let stamp = stamp_path(image);
        if let Some(digest) = read_stamp(&stamp, &before) {
            return Ok(digest);
        }
        let digest = tree_digest(image).map_err(unreadable)?;
        let after = fingerprint(image).map_err(unreadable)?;
        if before == after {
            let _ = write_stamp(&stamp, &after, &digest);
        }
        Ok(digest)
    }
}

/// The file that holds the stamp of the folder `image`: beside it, with `.checked` after its name.
pub fn stamp_path(image: &Path) -> PathBuf {
    let mut name = image.file_name().unwrap_or_default().to_os_string();
    name.push(".checked");
    image.with_file_name(name)
}

/// The fingerprint of a folder: the SHA-256 of every entry's relative path, kind, size, mode,
/// modification and change times, inode and device, in the byte order of the paths, and the folder's
/// own. A change to any file moves its change time, which a program cannot set, so the fingerprint
/// changes with it; and a copy of the folder has other inodes, so it never has the original's.
#[cfg(unix)]
pub fn fingerprint(root: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{} is not a folder", root.display()),
        ));
    }
    // A guest image is a few hundred entries, read in a millisecond by one thread.
    let mut found = vec![(Vec::new(), meta)];
    let mut folders = vec![(root.to_path_buf(), Vec::new())];
    while let Some((folder, relative)) = folders.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let mut name = relative.clone();
            if !name.is_empty() {
                name.push(b'/');
            }
            name.extend_from_slice(entry.file_name().as_bytes());
            let meta = fs::symlink_metadata(entry.path())?;
            if meta.is_dir() {
                folders.push((entry.path(), name.clone()));
            }
            found.push((name, meta));
        }
    }
    let mut entries = found;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    hasher.update(STAMP_HEADER.as_bytes());
    for (relative, meta) in entries {
        hasher.update(&relative);
        hasher.update([0]);
        for number in [
            meta.mode() as i64,
            meta.size() as i64,
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.ino() as i64,
            meta.dev() as i64,
        ] {
            hasher.update(number.to_be_bytes());
        }
    }
    Ok(crate::hex(&hasher.finalize()))
}

/// A guest image is a Linux tree; Windows has no sandbox to check one for.
#[cfg(not(unix))]
pub fn fingerprint(_root: &Path) -> io::Result<String> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// The digest a stamp records, when the stamp is for `fingerprint`; `None` for no stamp, another
/// fingerprint, or a file that is not a stamp.
fn read_stamp(path: &Path, fingerprint: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    if lines.next()? != STAMP_HEADER || lines.next()? != fingerprint {
        return None;
    }
    let digest = lines.next()?;
    let valid = digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    valid.then(|| digest.to_string())
}

/// Writes a stamp in one move, so a reader sees the old stamp or the new one, never half of one.
fn write_stamp(path: &Path, fingerprint: &str, digest: &str) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let temporary = path.with_file_name(name);
    let mut file = fs::File::create(&temporary)?;
    writeln!(file, "{STAMP_HEADER}\n{fingerprint}\n{digest}")?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

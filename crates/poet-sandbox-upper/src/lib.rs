//! The form of an overlay's upper folder: the folder a layer workspace's changes are written to,
//! over the caller's folder. It is overlayfs's, as a file-sharing server writes it for a guest's
//! kernel: a special file the guest makes is an empty regular file whose real type and mode are in
//! the attribute [`OVERRIDE`], a deleted path is such a file of the character-device type (a
//! whiteout), and a folder made again over a deleted one carries [`OPAQUE`].
//!
//! Every reader and writer of the form uses this crate, so the form is kept in one place.
//!
//! ```
//! # #[cfg(target_os = "macos")] {
//! use poet_sandbox_upper::{classify, write_whiteout, Upper};
//! let dir = tempfile::tempdir().unwrap();
//! let gone = dir.path().join("gone.txt");
//! write_whiteout(&gone).unwrap();
//! assert_eq!(classify(&gone).unwrap().map(|(kind, _)| kind), Some(Upper::Whiteout));
//! # }
//! ```

#![warn(missing_docs)]

use std::fs;
use std::io;
use std::path::Path;

/// The attribute in which the file-sharing server keeps the owner and the mode the guest gave a
/// path: `UID:GID:0MODE`, the mode in octal with its type bits.
pub const OVERRIDE: &str = "user.containers.override_stat";
/// The attribute overlayfs sets on a folder that replaced a deleted folder of the lower layer.
pub const OPAQUE: &str = "trusted.overlay.opaque";
/// The type bits of a mode.
pub const TYPE_BITS: u32 = 0o170_000;
/// The character-device type a whiteout has.
pub const CHAR_DEVICE: u32 = 0o020_000;

/// What an entry of the upper folder is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upper {
    /// A file, written or made.
    File,
    /// A symbolic link.
    Symlink,
    /// A folder; `opaque` when it hides the lower folder at its path.
    Directory {
        /// Whether the lower folder's entries are hidden under it.
        opaque: bool,
    },
    /// The path is deleted.
    Whiteout,
}

/// What `path` is, with its metadata; `None` when nothing is there, or it is a device, a pipe or a
/// socket, which is no change of a project.
pub fn classify(path: &Path) -> io::Result<Option<(Upper, fs::Metadata)>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let kind = if is_whiteout(path, &meta) {
        Upper::Whiteout
    } else if meta.is_symlink() {
        Upper::Symlink
    } else if meta.is_dir() {
        Upper::Directory {
            opaque: xattr(path, OPAQUE).is_some_and(|value| value.starts_with(b"y")),
        }
    } else if meta.is_file() {
        Upper::File
    } else {
        return Ok(None);
    };
    Ok(Some((kind, meta)))
}

/// The mode the guest gave `path`, from [`OVERRIDE`], with its type bits.
pub fn override_mode(path: &Path) -> Option<u32> {
    let value = xattr(path, OVERRIDE)?;
    let text = std::str::from_utf8(&value).ok()?;
    let mode = text.trim_end_matches('\0').rsplit(':').next()?;
    u32::from_str_radix(mode, 8).ok()
}

/// The permission bits of an entry of the upper folder as the guest sees them.
pub fn guest_permissions(path: &Path, meta: &fs::Metadata) -> u32 {
    override_mode(path).map_or_else(|| host_permissions(meta), |mode| mode & 0o7777)
}

/// The permission bits of `meta` on this system.
#[cfg(unix)]
pub fn host_permissions(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

/// The permission bits of `meta` on this system.
#[cfg(not(unix))]
pub fn host_permissions(_meta: &fs::Metadata) -> u32 {
    0o644
}

/// A whiteout: a real character device numbered 0, or an empty file marked as one.
#[cfg(unix)]
fn is_whiteout(path: &Path, meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    if meta.file_type().is_char_device() {
        return meta.rdev() == 0;
    }
    meta.is_file()
        && meta.len() == 0
        && override_mode(path).is_some_and(|mode| mode & TYPE_BITS == CHAR_DEVICE)
}

#[cfg(not(unix))]
fn is_whiteout(_path: &Path, _meta: &fs::Metadata) -> bool {
    false
}

/// Marks `path` deleted: an empty file of the character-device type, as the file-sharing server
/// writes a whiteout. Whatever was at `path` goes first.
pub fn write_whiteout(path: &Path) -> io::Result<()> {
    remove(path)?;
    fs::File::create(path)?;
    set_override(path, CHAR_DEVICE)
}

/// Records `mode`, with its type bits, as the mode the guest gave `path`, owned by user 0.
pub fn set_override(path: &Path, mode: u32) -> io::Result<()> {
    set_xattr(path, OVERRIDE, format!("0:0:0{mode:o}").as_bytes())
}

/// Marks the folder `path` opaque: the lower folder's entries are hidden under it.
pub fn set_opaque(path: &Path) -> io::Result<()> {
    set_xattr(path, OPAQUE, b"y")
}

/// Removes what is at `path`, whatever it is; nothing there is fine.
fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// The value of the extended attribute `name` of `path`, not following a link; `None` when it has
/// none or it cannot be read. Values longer than 256 bytes are not read: the attributes read here
/// are short.
#[cfg(target_os = "macos")]
fn xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = CString::new(name).ok()?;
    let mut buf = [0u8; 256];
    // SAFETY: both strings are valid and NUL-terminated, and `buf` is writable for its length.
    let len = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    (len >= 0).then(|| buf[..len as usize].to_vec())
}

#[cfg(target_os = "linux")]
fn xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = CString::new(name).ok()?;
    let mut buf = [0u8; 256];
    // SAFETY: both strings are valid and NUL-terminated, and `buf` is writable for its length.
    let len = unsafe {
        libc::lgetxattr(
            path.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    (len >= 0).then(|| buf[..len as usize].to_vec())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn xattr(_path: &Path, _name: &str) -> Option<Vec<u8>> {
    None
}

/// Sets the extended attribute `name` of `path` to `value`, not following a link.
#[cfg(target_os = "macos")]
fn set_xattr(path: &Path, name: &str, value: &[u8]) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes())?;
    let name = CString::new(name)?;
    // SAFETY: both strings are valid and NUL-terminated, and `value` is readable for its length.
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Sets the extended attribute `name` of `path` to `value`, not following a link.
#[cfg(target_os = "linux")]
fn set_xattr(path: &Path, name: &str, value: &[u8]) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes())?;
    let name = CString::new(name)?;
    // SAFETY: both strings are valid and NUL-terminated, and `value` is readable for its length.
    let result = unsafe {
        libc::lsetxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// No extended attributes here: the form cannot be written.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn set_xattr(_path: &Path, _name: &str, _value: &[u8]) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_entry_reads_back_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        fs::write(p.join("file"), "x").unwrap();
        std::os::unix::fs::symlink("file", p.join("link")).unwrap();
        fs::create_dir(p.join("folder")).unwrap();
        fs::create_dir(p.join("again")).unwrap();
        set_opaque(&p.join("again")).unwrap();
        fs::write(p.join("gone"), "replaced").unwrap();
        write_whiteout(&p.join("gone")).unwrap();
        let kind = |name: &str| classify(&p.join(name)).unwrap().map(|(k, _)| k);
        assert_eq!(kind("file"), Some(Upper::File));
        assert_eq!(kind("link"), Some(Upper::Symlink));
        assert_eq!(kind("folder"), Some(Upper::Directory { opaque: false }));
        assert_eq!(kind("again"), Some(Upper::Directory { opaque: true }));
        assert_eq!(kind("gone"), Some(Upper::Whiteout));
        assert_eq!(kind("nothing"), None);
    }

    #[test]
    fn the_guests_mode_is_the_overrides_and_else_the_hosts() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tool");
        fs::write(&file, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let meta = fs::metadata(&file).unwrap();
        assert_eq!(guest_permissions(&file, &meta), 0o644);
        set_override(&file, 0o100_755).unwrap();
        assert_eq!(guest_permissions(&file, &meta), 0o755);
        assert_eq!(override_mode(&file), Some(0o100_755));
    }

    #[test]
    fn an_empty_file_without_the_mark_is_a_file_and_a_whiteout_replaces_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty");
        fs::write(&empty, "").unwrap();
        assert_eq!(classify(&empty).unwrap().map(|(k, _)| k), Some(Upper::File));
        let folder = dir.path().join("folder");
        fs::create_dir_all(folder.join("inside")).unwrap();
        write_whiteout(&folder).unwrap();
        assert_eq!(
            classify(&folder).unwrap().map(|(k, _)| k),
            Some(Upper::Whiteout)
        );
    }
}

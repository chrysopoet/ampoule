//! The calls into the system. The only `unsafe` of this crate is here, and each block says why it is
//! sound.

use std::fs::File;
use std::io;
use std::path::Path;

/// Opens a file for reading, so that another process may replace it while it is open (ADR 0082).
/// On Windows a file opened without `FILE_SHARE_DELETE` cannot be renamed over: a save by the
/// user's editor, or a command in the copy, would be refused while apply reads it. Elsewhere a
/// rename over an open file already succeeds.
#[cfg(windows)]
pub(crate) fn open_shared(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    /// `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`.
    const SHARE_ALL: u32 = 0x7;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(SHARE_ALL)
        .open(path)
}

#[cfg(not(windows))]
pub(crate) fn open_shared(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Copies the content and permissions of the file `from` into the new file `to`, reading `from`
/// with `open_shared` (ADR 0082). `std::fs::copy` opens its source without delete sharing, so on
/// Windows it would refuse a replace of `from` while it copies.
pub(crate) fn copy_shared(from: &Path, to: &Path) -> io::Result<u64> {
    let mut source = open_shared(from)?;
    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    let copied = io::copy(&mut source, &mut target)?;
    target.set_permissions(source.metadata()?.permissions())?;
    Ok(copied)
}

/// Clones the whole folder `from` to `to` in one call, which must not exist. Only macOS (APFS) can;
/// elsewhere it fails and the caller copies.
#[cfg(target_os = "macos")]
pub(crate) fn clone_tree(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both are valid NUL-terminated strings that live through the call, and `clonefile`
    // only reads them.
    let result = unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn clone_tree(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Clones one file to `to`, which must not exist (a reflink). Only Linux file systems that have it
/// can; elsewhere, and on the others, it fails and the caller copies.
#[cfg(target_os = "linux")]
pub(crate) fn clone_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::fs::{File, OpenOptions};
    use std::os::fd::AsRawFd;
    /// `FICLONE` of `<linux/fs.h>`: `_IOW(0x94, 9, int)`.
    const FICLONE: libc::c_ulong = 0x4004_9409;
    let source = File::open(from)?;
    let target = OpenOptions::new().write(true).create_new(true).open(to)?;
    // SAFETY: both descriptors are open and owned by the files above for the whole call, and
    // `FICLONE` takes the source descriptor as its argument and reads no memory.
    let result = unsafe { libc::ioctl(target.as_raw_fd(), FICLONE, source.as_raw_fd()) };
    if result == 0 {
        Ok(())
    } else {
        let error = io::Error::last_os_error();
        drop(target);
        let _ = std::fs::remove_file(to);
        Err(error)
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn clone_file(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Makes a symbolic link at `link` that points to `target`, by the sandbox crate's one function on
/// every system (ADR 0080). A system that refuses it returns its error; nothing is skipped.
pub(crate) fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    ampoule_sandbox::make_symlink(target, link)
}

/// The value of the extended attribute `name` of `path`, not following a link; `None` when it has
/// none or it cannot be read. Values longer than 256 bytes are not read: the attributes read here
/// are short.
#[cfg(target_os = "macos")]
pub(crate) fn xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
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

/// The value of the extended attribute `name` of `path`, not following a link; `None` when it has
/// none or it cannot be read.
#[cfg(target_os = "linux")]
pub(crate) fn xattr(path: &Path, name: &str) -> Option<Vec<u8>> {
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
pub(crate) fn xattr(_path: &Path, _name: &str) -> Option<Vec<u8>> {
    None
}

/// Sets the extended attribute `name` of `path` to `value`, not following a link. Used by tests that
/// write a layer as the file-sharing server would.
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn set_xattr(path: &Path, name: &str, value: &[u8]) -> io::Result<()> {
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
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

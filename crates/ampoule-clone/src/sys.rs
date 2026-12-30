//! The calls into the system. The only `unsafe` of this crate is here, and each block says why it is
//! sound.

use std::fs::File;
use std::io;
use std::path::Path;

/// Opens a file for reading, so that another process may replace it while it is open.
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
/// with `open_shared`. `std::fs::copy` opens its source without delete sharing, so on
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
/// every system. A system that refuses it returns its error; nothing is skipped.
pub(crate) fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    ampoule_sandbox::make_symlink(target, link)
}

/// Updates access and modification times of `path` to now without following symbolic links.
#[cfg(unix)]
pub(crate) fn touch_no_follow(path: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `path` is a valid NUL-terminated string, and a null times pointer instructs
    // `utimensat` to update both access and modification times to the current system clock.
    let result = unsafe {
        libc::utimensat(
            libc::AT_FDCWD,
            path.as_ptr(),
            std::ptr::null(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Updates modification time of regular files on non-Unix systems.
#[cfg(not(unix))]
pub(crate) fn touch_no_follow(path: &Path) -> io::Result<()> {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
    Ok(())
}

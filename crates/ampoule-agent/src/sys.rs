//! The calls into the system. The only `unsafe` of this crate is here, and each block says why it is
//! sound.

/// Kills every process of the process group `group` that is left.
pub fn kill_group(group: i32) {
    // SAFETY: `kill` takes two integers and reads no memory. A negative first argument names the
    // group, and a group that no longer exists only makes it return an error, which is ignored.
    unsafe {
        libc::kill(-group, libc::SIGKILL);
    }
}

/// Reaps every child of this process that is in the process group `group`, so a process the command
/// left running does not stay a zombie. Returns when there is none left.
pub fn reap_group(group: i32) {
    loop {
        let mut status = 0;
        // SAFETY: `status` is a valid integer that lives through the call, and a negative first
        // argument waits for any child in that group.
        let result = unsafe { libc::waitpid(-group, &mut status, 0) };
        if result < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return;
        }
    }
}

/// Starts `command` in a session of its own: it has no controlling terminal, so nothing
/// it runs can wait on one, and the session is its process group, whose id is its process id.
pub fn in_own_session(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs in the child between fork and exec, and calls only `setsid`, which is
    // async-signal-safe and touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Starts `command` in a session of its own whose controlling terminal is its standard input, which
/// the caller has made a terminal.
pub fn in_own_session_with_terminal(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs in the child between fork and exec, and calls only `setsid` and
    // `ioctl` on descriptor 0, which are async-signal-safe and touch no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// A pseudo-terminal of `rows` and `cols`: its controlling end and its terminal end.
pub fn open_terminal(
    rows: u16,
    cols: u16,
) -> std::io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let mut controlling = -1;
    let mut terminal = -1;
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: the two integers and the size live through the call; the name and the settings are
    // null, which `openpty` accepts.
    let result = unsafe {
        libc::openpty(
            &mut controlling,
            &mut terminal,
            std::ptr::null_mut(),
            std::ptr::null_mut::<libc::termios>() as _,
            &size as *const libc::winsize as _,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `openpty` succeeded, so both are open descriptors that nothing else owns.
    Ok(unsafe {
        (
            OwnedFd::from_raw_fd(controlling),
            OwnedFd::from_raw_fd(terminal),
        )
    })
}

/// Gives the terminal whose controlling end is `fd` a new size.
pub fn set_terminal_size(fd: std::os::fd::BorrowedFd<'_>, rows: u16, cols: u16) {
    use std::os::fd::AsRawFd;
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `size` lives through the call, and `TIOCSWINSZ` reads one `winsize`. A failure leaves
    // the size as it was, which is not worth stopping the command for.
    unsafe {
        libc::ioctl(fd.as_raw_fd(), libc::TIOCSWINSZ as _, &size);
    }
}

/// A pipe: its read end and its write end. Closing the write end wakes a [`wait_hangup`] on the read
/// end.
pub fn wake_pipe() -> std::io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let mut fds = [0; 2];
    // SAFETY: `fds` is an array of two integers that lives through the call, as `pipe` needs.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `pipe` succeeded, so both are open descriptors that nothing else owns.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Waits until the connection `connection` ends or has something to read, and returns true; or
/// until the pipe whose read end is `wake` is closed, and returns false. An error of the call counts
/// as ended, so a command is never left running on a connection that cannot be watched.
pub fn wait_hangup(
    connection: std::os::fd::BorrowedFd<'_>,
    wake: std::os::fd::BorrowedFd<'_>,
) -> bool {
    use std::os::fd::AsRawFd;
    let mut watched = [
        libc::pollfd {
            fd: connection.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        // SAFETY: `watched` is an array of two valid `pollfd`s that lives through the call, and the
        // count says two.
        let result = unsafe { libc::poll(watched.as_mut_ptr(), 2, -1) };
        if result < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return true;
        }
        if watched[0].revents != 0 {
            return true;
        }
        if watched[1].revents != 0 {
            return false;
        }
    }
}

/// Mounts a file system of type `fstype` from `source` at `target`, made first if it is not there;
/// read-only when `read_only`. A target that already has this mount is left as it is.
#[cfg(target_os = "linux")]
pub fn mount_fs(fstype: &str, source: &str, target: &str, read_only: bool) -> std::io::Result<()> {
    use std::ffi::CString;
    std::fs::create_dir_all(target)?;
    let c = |text: &str| {
        CString::new(text).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    };
    let (fstype, source, target) = (c(fstype)?, c(source)?, c(target)?);
    let flags = if read_only { libc::MS_RDONLY } else { 0 };
    // SAFETY: the three strings are valid, nul-terminated and live through the call; the data
    // argument is null, which `mount` accepts.
    let result = unsafe {
        libc::mount(
            source.as_ptr(),
            target.as_ptr(),
            fstype.as_ptr(),
            flags,
            std::ptr::null(),
        )
    };
    if result != 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EBUSY) {
            return Err(error);
        }
    }
    Ok(())
}

/// Sets the read-ahead of the file system mounted at `target` to `kib` KiB, through the backing
/// device the kernel names by its numbers in `/sys/class/bdi`.
#[cfg(target_os = "linux")]
pub fn set_read_ahead(target: &str, kib: u32) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(target)?.dev();
    let (major, minor) = (libc::major(dev), libc::minor(dev));
    std::fs::write(
        format!("/sys/class/bdi/{major}:{minor}/read_ahead_kb"),
        kib.to_string(),
    )
}

/// Mounts the file system `fstype` from `source` at `target`, made if it is not there, with the
/// options `data`, read-only when `read_only` is set.
#[cfg(target_os = "linux")]
pub fn mount_data(
    fstype: &str,
    source: &str,
    target: &str,
    data: &str,
    read_only: bool,
) -> std::io::Result<()> {
    use std::ffi::CString;
    std::fs::create_dir_all(target)?;
    let c = |text: &str| {
        CString::new(text).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    };
    let (fstype, source, target, data) = (c(fstype)?, c(source)?, c(target)?, c(data)?);
    let flags = if read_only { libc::MS_RDONLY } else { 0 };
    // SAFETY: the four strings are valid, nul-terminated and live through the call; `mount` reads
    // the data argument as a string of options.
    let result = unsafe {
        libc::mount(
            source.as_ptr(),
            target.as_ptr(),
            fstype.as_ptr(),
            flags,
            data.as_ptr().cast(),
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Removes the network interface `name` over netlink (`RTM_DELLINK`). An interface that is not
/// there is not an error.
#[cfg(target_os = "linux")]
pub fn delete_link(name: &str) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::fd::{FromRawFd, OwnedFd};
    let cname =
        CString::new(name).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    // SAFETY: `cname` is a valid, nul-terminated string that lives through the call.
    let index = unsafe { libc::if_nametoindex(cname.as_ptr()) };
    if index == 0 {
        return Ok(());
    }
    // SAFETY: `socket` takes three integers and reads no memory.
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `socket` returned a descriptor that nothing else owns.
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    /// The kernel's `struct ifinfomsg` (linux/rtnetlink.h), declared here because the libc crate's
    /// has a private field.
    #[repr(C)]
    struct InterfaceInfo {
        family: u8,
        pad: u8,
        kind: u16,
        index: i32,
        flags: u32,
        change: u32,
    }
    #[repr(C)]
    struct Request {
        header: libc::nlmsghdr,
        info: InterfaceInfo,
    }
    let request = Request {
        header: libc::nlmsghdr {
            nlmsg_len: std::mem::size_of::<Request>() as u32,
            nlmsg_type: libc::RTM_DELLINK,
            nlmsg_flags: (libc::NLM_F_REQUEST | libc::NLM_F_ACK) as u16,
            nlmsg_seq: 1,
            nlmsg_pid: 0,
        },
        info: InterfaceInfo {
            family: libc::AF_UNSPEC as u8,
            pad: 0,
            kind: 0,
            index: index as i32,
            flags: 0,
            change: 0,
        },
    };
    use std::os::fd::AsRawFd;
    // SAFETY: `request` is a plain C struct that lives through the call, and the length is its size.
    let sent = unsafe {
        libc::send(
            socket.as_raw_fd(),
            &request as *const Request as *const libc::c_void,
            std::mem::size_of::<Request>(),
            0,
        )
    };
    if sent < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut answer = [0u8; 256];
    // SAFETY: `answer` is a buffer of its stated length that lives through the call.
    let read = unsafe {
        libc::recv(
            socket.as_raw_fd(),
            answer.as_mut_ptr() as *mut libc::c_void,
            answer.len(),
            0,
        )
    };
    if read < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // The answer is an `nlmsgerr` after its header: an error of 0 is the acknowledgement.
    let header = std::mem::size_of::<libc::nlmsghdr>();
    if (read as usize) < header + 4 {
        return Err(std::io::Error::other("a short netlink answer"));
    }
    let error = i32::from_ne_bytes([
        answer[header],
        answer[header + 1],
        answer[header + 2],
        answer[header + 3],
    ]);
    if error != 0 {
        return Err(std::io::Error::from_raw_os_error(-error));
    }
    Ok(())
}

/// Listens for connections on vsock `port`, from any host, and returns the listening descriptor.
#[cfg(target_os = "linux")]
pub fn listen_vsock(port: u32) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{FromRawFd, OwnedFd};
    // SAFETY: `socket` has no pointer arguments. A descriptor it returns is owned by nothing else,
    // so `OwnedFd` takes it over exactly once.
    let fd = unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a descriptor that we own and that is open.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let address = libc::sockaddr_vm {
        svm_family: libc::AF_VSOCK as libc::sa_family_t,
        svm_reserved1: 0,
        svm_port: port,
        svm_cid: libc::VMADDR_CID_ANY,
        svm_zero: [0; 4],
    };
    use std::os::fd::AsRawFd;
    // SAFETY: `address` is a valid `sockaddr_vm` that lives through the call, and the length
    // passed is its size.
    let bound = unsafe {
        libc::bind(
            fd.as_raw_fd(),
            &address as *const libc::sockaddr_vm as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_vm>() as libc::socklen_t,
        )
    };
    // SAFETY: `fd` is an open socket.
    if bound < 0 || unsafe { libc::listen(fd.as_raw_fd(), 16) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(fd)
}

/// Waits for a connection on the listening descriptor `listener` and returns it.
#[cfg(target_os = "linux")]
pub fn accept(listener: &std::os::fd::OwnedFd) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: `listener` is an open socket; null address pointers ask for no peer address.
    let fd = unsafe {
        libc::accept4(
            listener.as_raw_fd(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            libc::SOCK_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Connects to the host (vsock CID 2) on `port`, and returns the connected socket.
#[cfg(target_os = "linux")]
pub fn connect_host(port: u32) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{FromRawFd, OwnedFd};
    /// The context id of the host, as `VMADDR_CID_HOST` names it.
    const HOST_CID: u32 = 2;
    // SAFETY: `socket` has no pointer arguments. A descriptor it returns is owned by nothing else,
    // so `OwnedFd` takes it over exactly once.
    let fd = unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a descriptor that we own and that is open.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let address = libc::sockaddr_vm {
        svm_family: libc::AF_VSOCK as libc::sa_family_t,
        svm_reserved1: 0,
        svm_port: port,
        svm_cid: HOST_CID,
        svm_zero: [0; 4],
    };
    use std::os::fd::AsRawFd;
    // SAFETY: `address` is a valid `sockaddr_vm` that lives through the call, and the length passed
    // is its size.
    let connected = unsafe {
        libc::connect(
            fd.as_raw_fd(),
            &address as *const libc::sockaddr_vm as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_vm>() as libc::socklen_t,
        )
    };
    if connected < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(fd)
}

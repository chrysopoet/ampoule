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

/// Starts `command` in a session of its own (ADR 0030): it has no controlling terminal, so nothing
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

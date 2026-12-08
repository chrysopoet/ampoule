//! Links to the host's loopback ports (ADR 0030) and sockets (ADR 0047): a Unix socket whose every
//! connection is carried, byte for byte, to one port on `127.0.0.1` or to one Unix socket of the
//! host, connected when the connection comes. The core decided what is granted; this only carries.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use ampoule_sandbox::{Error, PortLink};

/// A link that is open.
struct UnixPortLink {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl PortLink for UnixPortLink {
    fn address(&self) -> &Path {
        &self.socket
    }

    fn close(mut self: Box<Self>) {
        self.stop.store(true, Ordering::SeqCst);
        // A connection wakes the accept, which then sees the stop.
        let _ = UnixStream::connect(&self.socket);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Where a link carries its connections.
#[derive(Clone)]
pub(crate) enum Target {
    /// A port of the host's `127.0.0.1`.
    Port(u16),
    /// A Unix socket of the host.
    Socket(PathBuf),
}

/// A stream a link can carry: either kind of host connection, and the guest's.
trait Carried: Read + Write + Send + Sized + 'static {
    fn split(&self) -> io::Result<Self>;
    fn end_writing(&self);
}

impl Carried for TcpStream {
    fn split(&self) -> io::Result<Self> {
        self.try_clone()
    }
    fn end_writing(&self) {
        let _ = self.shutdown(Shutdown::Write);
    }
}

impl Carried for UnixStream {
    fn split(&self) -> io::Result<Self> {
        self.try_clone()
    }
    fn end_writing(&self) {
        let _ = self.shutdown(Shutdown::Write);
    }
}

/// Opens a link to `target`, its socket in a folder of its own under `folder`.
pub(crate) fn open(folder: &Path, target: Target) -> Result<Box<dyn PortLink>, Error> {
    let failed = Error::EgressFailed;
    std::fs::create_dir_all(folder).map_err(failed)?;
    let dir = tempfile::Builder::new()
        .prefix("port")
        .tempdir_in(folder)
        .map_err(failed)?;
    let socket = dir.path().join("link.sock");
    if socket.as_os_str().len() >= crate::SOCKET_PATH_LIMIT {
        return Err(failed(io::Error::other(format!(
            "the socket path is too long: {}",
            socket.display()
        ))));
    }
    let listener = UnixListener::bind(&socket).map_err(failed)?;
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let stop = stop.clone();
        thread::spawn(move || {
            for guest in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(guest) = guest else { continue };
                let target = target.clone();
                thread::spawn(move || {
                    let connected = match &target {
                        Target::Port(port) => TcpStream::connect(("127.0.0.1", *port))
                            .map(|host| carry(guest.split(), at_once(host))),
                        Target::Socket(path) => {
                            UnixStream::connect(path).map(|host| carry(guest.split(), host))
                        }
                    };
                    // Nothing listens there: the guest's connection is closed, as a closed port's is.
                    if connected.is_err() {
                        let _ = guest.shutdown(Shutdown::Both);
                    }
                });
            }
        })
    };
    Ok(Box::new(UnixPortLink {
        _dir: dir,
        socket,
        stop,
        worker: Some(worker),
    }))
}

/// `host`, set to send each write at once: the link carries a program's bytes as they come, and
/// Nagle's algorithm would hold a small write until the one before it is acknowledged.
fn at_once(host: TcpStream) -> TcpStream {
    let _ = host.set_nodelay(true);
    host
}

/// Copies both ways until both sides have finished; each side that ends sends its end on.
fn carry<H: Carried>(guest: io::Result<UnixStream>, host: H) {
    let (Ok(guest), Ok(mut host_reader)) = (guest, host.split()) else {
        return;
    };
    let Ok(mut guest_reader) = guest.split() else {
        return;
    };
    let (mut guest_writer, mut host_writer) = (guest, host);
    let up = thread::spawn(move || {
        let _ = io::copy(&mut guest_reader, &mut host_writer);
        host_writer.end_writing();
    });
    let _ = io::copy(&mut host_reader, &mut guest_writer);
    guest_writer.end_writing();
    let _ = up.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A regression test: the host side of a port link sends each write at once.
    #[test]
    fn the_host_side_of_a_port_link_sends_each_write_at_once() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let host = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        assert!(!host.nodelay().unwrap(), "off until the link sets it");
        assert!(at_once(host).nodelay().unwrap());
    }
}

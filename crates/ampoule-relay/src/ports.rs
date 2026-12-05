//! Links to the host's loopback ports (ADR 0037): a Unix socket whose every connection is carried,
//! byte for byte, to one port on `127.0.0.1`. The core decided the port is granted; this only
//! carries.

use std::io;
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

/// Opens a link to `port` on `127.0.0.1`, its socket in a folder of its own under `folder`.
pub(crate) fn open(folder: &Path, port: u16) -> Result<Box<dyn PortLink>, Error> {
    let failed = Error::EgressFailed;
    std::fs::create_dir_all(folder).map_err(failed)?;
    let dir = tempfile::Builder::new()
        .prefix("port")
        .tempdir_in(folder)
        .map_err(failed)?;
    let socket = dir.path().join(format!("{port}.sock"));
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
                thread::spawn(move || match TcpStream::connect(("127.0.0.1", port)) {
                    Ok(host) => carry(guest, host),
                    Err(_) => {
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

/// Copies both ways until both sides have finished; each side that ends sends its end on.
fn carry(guest: UnixStream, host: TcpStream) {
    let (Ok(mut guest_reader), Ok(mut host_reader)) = (guest.try_clone(), host.try_clone()) else {
        return;
    };
    let (mut guest_writer, mut host_writer) = (guest, host);
    let up = thread::spawn(move || {
        let _ = io::copy(&mut guest_reader, &mut host_writer);
        let _ = host_writer.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut host_reader, &mut guest_writer);
    let _ = guest_writer.shutdown(Shutdown::Write);
    let _ = up.join();
}

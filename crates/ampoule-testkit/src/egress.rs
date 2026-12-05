//! A fake egress: relays that answer the guest's requests by the rules, and contact no host. It can
//! refuse to listen on demand.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ampoule_sandbox::{Decision, Egress, EgressRules, Error, Relay};

/// An [`Egress`] whose relays answer each plain HTTP request by the rules: `200` with the body
/// `fake answer` for a host the rules allow, and `403` with the `egress_denied` body for any other.
/// Each request is recorded as a [`Decision`], and no host is ever contacted. On a system without
/// Unix sockets its relays take no requests. It can fail to open.
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeEgress {
    /// The relay cannot listen: every open fails with [`Error::EgressFailed`].
    pub cannot_listen: bool,
}

impl Egress for FakeEgress {
    #[cfg(unix)]
    fn open_port(&self, port: u16) -> Result<Box<dyn ampoule_sandbox::PortLink>, Error> {
        if self.cannot_listen {
            return Err(Error::EgressFailed(io::Error::other("cannot listen")));
        }
        fake_port::open(port)
    }

    #[cfg(not(unix))]
    fn open_port(&self, _port: u16) -> Result<Box<dyn ampoule_sandbox::PortLink>, Error> {
        Err(Error::EgressFailed(io::Error::from(
            io::ErrorKind::Unsupported,
        )))
    }

    fn open(&self, rules: &EgressRules) -> Result<Box<dyn Relay>, Error> {
        if self.cannot_listen {
            return Err(Error::EgressFailed(io::Error::other("cannot listen")));
        }
        FakeRelay::open(rules.clone()).map(|relay| Box::new(relay) as Box<dyn Relay>)
    }
}

/// A relay of [`FakeEgress`].
pub struct FakeRelay {
    /// Holds the socket's folder, which goes with the relay.
    _folder: tempfile::TempDir,
    address: PathBuf,
    decisions: Arc<Mutex<Vec<Decision>>>,
    #[cfg(unix)]
    listener: Option<std::thread::JoinHandle<()>>,
}

impl FakeRelay {
    #[cfg(unix)]
    fn open(rules: EgressRules) -> Result<FakeRelay, Error> {
        use std::os::unix::net::UnixListener;
        let folder = tempfile::Builder::new()
            .prefix("ampoule-fake-relay-")
            .tempdir()
            .map_err(Error::EgressFailed)?;
        let address = folder.path().join("relay.sock");
        let listener = UnixListener::bind(&address).map_err(Error::EgressFailed)?;
        let decisions = Arc::new(Mutex::new(Vec::new()));
        let recorded = decisions.clone();
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                // A connection with nothing in it is the relay's own signal to close.
                if !answer(stream, &rules, &recorded) {
                    break;
                }
            }
        });
        Ok(FakeRelay {
            _folder: folder,
            address,
            decisions,
            listener: Some(thread),
        })
    }

    #[cfg(not(unix))]
    fn open(_rules: EgressRules) -> Result<FakeRelay, Error> {
        let folder = tempfile::Builder::new()
            .prefix("ampoule-fake-relay-")
            .tempdir()
            .map_err(Error::EgressFailed)?;
        let address = folder.path().join("relay.sock");
        Ok(FakeRelay {
            _folder: folder,
            address,
            decisions: Arc::new(Mutex::new(Vec::new())),
        })
    }
}

/// Answers one connection by the rules, and records its decision. `false` for an empty connection,
/// which asks the relay to stop.
#[cfg(unix)]
fn answer(
    mut stream: std::os::unix::net::UnixStream,
    rules: &EgressRules,
    decisions: &Mutex<Vec<Decision>>,
) -> bool {
    use std::io::{Read, Write};
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => break,
        }
    }
    if head.is_empty() {
        return false;
    }
    let text = String::from_utf8_lossy(&head);
    let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
    let host = text
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("host")
                .then(|| value.trim().to_string())
        })
        .and_then(|value| ampoule_sandbox::Host::from_header(&value));
    let reply = match host {
        Some(host) => {
            let decision = rules.decide(&host, 80, &path);
            let allowed = decision.allowed;
            decisions.lock().expect("decisions").push(decision);
            if allowed {
                "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nfake answer"
                    .to_string()
            } else {
                let body = rules.denied_body(&host);
                format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            }
        }
        None => {
            "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
        }
    };
    let _ = stream.write_all(reply.as_bytes());
    true
}

impl FakeRelay {
    /// Stops the listener, if it runs, and waits for it.
    fn stop(&mut self) {
        #[cfg(unix)]
        if let Some(thread) = self.listener.take() {
            let _ = std::os::unix::net::UnixStream::connect(&self.address);
            let _ = thread.join();
        }
    }
}

impl Relay for FakeRelay {
    fn address(&self) -> &Path {
        &self.address
    }

    fn decisions(&self) -> Vec<Decision> {
        self.decisions.lock().expect("decisions").clone()
    }

    fn close(mut self: Box<Self>) -> Result<Vec<Decision>, Error> {
        self.stop();
        let decisions = self.decisions();
        let _ = std::fs::remove_file(&self.address);
        Ok(decisions)
    }
}

impl Drop for FakeRelay {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The fake's port link: a Unix socket in a folder of its own whose connections are carried to the
/// port, as the contract asks of every egress.
#[cfg(unix)]
mod fake_port {
    use std::io;
    use std::net::{Shutdown, TcpStream};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;

    use ampoule_sandbox::{Error, PortLink};

    struct Link {
        _dir: tempfile::TempDir,
        socket: PathBuf,
        stop: Arc<AtomicBool>,
    }

    impl PortLink for Link {
        fn address(&self) -> &Path {
            &self.socket
        }
        fn close(self: Box<Self>) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = UnixStream::connect(&self.socket);
        }
    }

    pub(super) fn open(port: u16) -> Result<Box<dyn PortLink>, Error> {
        let dir = tempfile::Builder::new()
            .prefix("p")
            .tempdir_in("/tmp")
            .map_err(Error::EgressFailed)?;
        let socket = dir.path().join("port.sock");
        let listener = UnixListener::bind(&socket).map_err(Error::EgressFailed)?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        thread::spawn(move || {
            for guest in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(guest) = guest else { continue };
                thread::spawn(move || {
                    let Ok(host) = TcpStream::connect(("127.0.0.1", port)) else {
                        let _ = guest.shutdown(Shutdown::Both);
                        return;
                    };
                    let (Ok(mut gr), Ok(mut hr)) = (guest.try_clone(), host.try_clone()) else {
                        return;
                    };
                    let (mut gw, mut hw) = (guest, host);
                    let up = thread::spawn(move || {
                        let _ = io::copy(&mut gr, &mut hw);
                        let _ = hw.shutdown(Shutdown::Write);
                    });
                    let _ = io::copy(&mut hr, &mut gw);
                    let _ = gw.shutdown(Shutdown::Write);
                    let _ = up.join();
                });
            }
        });
        Ok(Box::new(Link {
            _dir: dir,
            socket,
            stop,
        }))
    }
}

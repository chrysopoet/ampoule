//! The relay of the sandbox: the adapter of the core's `Egress` port. A
//! guest's requests go through poet-proxy's relay, which enforces the world's rules; this crate
//! opens it with poet-sandbox's placeholder, and keeps the links to the host's loopback ports
//! and sockets.
//!
//! The relay runs on Unix, where its socket is a Unix socket. A system without one has no relay.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]
#![cfg(unix)]

use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use poet_proxy_relay::Relays;
use poet_sandbox::{Decision, Egress, EgressRules, Error, Relay, PLACEHOLDER_PREFIX};

mod ports;

/// The longest path a Unix socket can have on macOS (104 bytes, with its terminator). Longer is
/// refused, since the socket could not be bound.
const SOCKET_PATH_LIMIT: usize = 100;

/// Opens relays and links on this machine. Each one's socket is made in a folder of its own under
/// `folder`.
pub struct RelayEgress {
    folder: PathBuf,
    relays: Relays,
}

impl RelayEgress {
    /// A relay that connects to a host with the system's own name lookup.
    pub fn new(folder: impl Into<PathBuf>) -> RelayEgress {
        let folder = folder.into();
        RelayEgress {
            relays: Relays::new(&folder, PLACEHOLDER_PREFIX),
            folder,
        }
    }

    /// Checks the certificates of inspected hosts against these roots, PEM certificates,
    /// instead of the Mozilla roots. Tests use it with a stand-in host and an authority of their own.
    pub fn with_upstream_roots(mut self, pem: impl Into<String>) -> RelayEgress {
        self.relays = self.relays.check_upstreams_with(pem);
        self
    }

    /// A relay that connects to a host name with `resolve`, and refuses any address that is not public
    ///, as the product does.
    pub fn with_resolver(
        folder: impl Into<PathBuf>,
        resolve: impl Fn(&str) -> io::Result<SocketAddr> + Send + Sync + 'static,
    ) -> RelayEgress {
        let mut egress = RelayEgress::new(folder);
        egress.relays = egress.relays.resolve_with(resolve);
        egress
    }

    /// A relay that connects to a host name with `resolve` and does not check the address, so a test
    /// can send an allowed name to a stand-in server on this machine. Only tests use it: the product
    /// refuses a private address, and a stand-in is on one. It exists only with the
    /// `test-stand-ins` feature, which the product never enables.
    #[cfg(feature = "test-stand-ins")]
    pub fn with_local_resolver(
        folder: impl Into<PathBuf>,
        resolve: impl Fn(&str) -> io::Result<SocketAddr> + Send + Sync + 'static,
    ) -> RelayEgress {
        let mut egress = RelayEgress::new(folder);
        egress.relays = egress.relays.resolve_locally_with(resolve);
        egress
    }
}

impl Egress for RelayEgress {
    fn open_port(&self, port: u16) -> Result<Box<dyn poet_sandbox::PortLink>, Error> {
        ports::open(&self.folder, ports::Target::Port(port))
    }

    fn open_socket(&self, path: &Path) -> Result<Box<dyn poet_sandbox::PortLink>, Error> {
        ports::open(&self.folder, ports::Target::Socket(path.to_path_buf()))
    }

    fn open(&self, rules: &EgressRules) -> Result<Box<dyn Relay>, Error> {
        let relay = self.relays.open(rules).map_err(Error::EgressFailed)?;
        Ok(Box::new(ProxyRelay(relay)))
    }
}

/// poet-proxy's relay, as the core's `Relay`.
struct ProxyRelay(poet_proxy_relay::Relay);

impl Relay for ProxyRelay {
    fn available(&self) -> bool {
        self.0.available()
    }

    fn address(&self) -> &Path {
        self.0.address()
    }

    fn decisions(&self) -> Vec<Decision> {
        self.0.decisions()
    }

    fn close(self: Box<Self>) -> Result<Vec<Decision>, Error> {
        Ok(self.0.close())
    }

    fn trust_anchor(&self) -> Option<String> {
        self.0.trust_anchor()
    }
}

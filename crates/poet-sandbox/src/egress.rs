//! The network of a command's world: the ports that carry a guest's requests
//! and links. The rules that decide, the hosts a guest may reach and the secrets bound to hosts, are
//! `poet-proxy`'s core, given here under their names.

use std::io;
use std::path::{Path, PathBuf};

use crate::{Error, PolicyProblem};

pub use poet_proxy::{
    is_public, Decision, Host, HostRule, NetworkSection, Secret, SecretBinding, Tunnel, PLAIN_PORT,
    TUNNEL_PORT,
};

/// The network rules of a world: which hosts it may reach, and which secrets go to which of them.
/// `poet-proxy`'s [`poet_proxy::Rules`].
pub use poet_proxy::Rules as EgressRules;

/// What a guest's placeholder starts with: `poet-sandbox-placeholder-`, then the secret's name.
pub const PLACEHOLDER_PREFIX: &str = "poet-sandbox-placeholder-";

/// The placeholder a guest holds in place of the secret `name`. It is fixed, so it is
/// the same on every run, and holds nothing of the value.
pub fn placeholder_for(name: &str) -> String {
    poet_proxy::placeholder(PLACEHOLDER_PREFIX, name)
}

/// `poet-proxy`'s errors, decided on by their identity, as this crate's codes.
impl From<poet_proxy::Error> for Error {
    fn from(error: poet_proxy::Error) -> Error {
        match error {
            poet_proxy::Error::BadHost(host) => Error::PolicyInvalid(PolicyProblem::BadHost(host)),
            poet_proxy::Error::BadSecretName(name) => {
                Error::PolicyInvalid(PolicyProblem::BadSecretName(name))
            }
            poet_proxy::Error::SecretEmpty(name) => {
                Error::PolicyInvalid(PolicyProblem::SecretEmpty(name))
            }
            poet_proxy::Error::BindingOutsideHosts { secret, host } => {
                Error::PolicyInvalid(PolicyProblem::BindingOutsideHosts { secret, host })
            }
            poet_proxy::Error::SecretMissing { name } => Error::SecretMissing { name },
        }
    }
}

/// The port that carries a guest's requests. An adapter opens a relay for a world's rules; the guest
/// reaches it at the relay's address, and nothing else on the host.
pub trait Egress {
    /// Opens a relay that enforces `rules`. Fails with [`Error::EgressFailed`] when it cannot listen.
    fn open(&self, rules: &EgressRules) -> Result<Box<dyn Relay>, Error>;

    /// Opens a link to `port` on the host's `127.0.0.1`. The core has decided the port
    /// is granted; the adapter only carries. Fails with [`Error::EgressFailed`] when it cannot
    /// listen.
    fn open_port(&self, port: u16) -> Result<Box<dyn PortLink>, Error>;

    /// Opens a link to the Unix socket `path` of the host, connected when each of the
    /// guest's connections comes. The core has decided the socket is granted; the adapter only
    /// carries. Fails with [`Error::EgressFailed`] when it cannot listen.
    fn open_socket(&self, path: &Path) -> Result<Box<dyn PortLink>, Error>;
}

/// A link to a port of the host's loopback, or to a socket of the host: a Unix
/// socket whose every connection is carried there. Dropping it closes it.
pub trait PortLink: Send {
    /// The Unix socket the guest's connections come to.
    fn address(&self) -> &Path;
    /// Stops taking connections.
    fn close(self: Box<Self>);
}

/// A Unix socket of the host that a guest reaches at `127.0.0.1:port`. Like a port, it
/// is a grant of everything that serves there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSocket {
    /// The socket, an absolute path.
    pub path: PathBuf,
    /// The guest's loopback port it is reached at.
    pub port: u16,
}

/// The guest's proxy port when the policy sets none: the loopback port in the guest where
/// the agent takes HTTP and HTTPS requests to the relay. A host port may not be the proxy port.
pub const DEFAULT_PROXY_PORT: u16 = 27631;

/// The trust bundle of a guest's root, which its HTTPS clients check certificates against.
pub const TRUST_BUNDLE: &str = "etc/ssl/certs/ca-certificates.crt";

/// Adds the certificate `pem` to the trust bundle in the root folder `image`, the world's own, so
/// the root image itself is never changed. The machine copies the root image's bundle up first,
/// so the certificate adds to it. Done for a world with a relay that inspects its tunnels.
pub fn trust_in(image: &Path, pem: &str) -> std::io::Result<()> {
    use std::io::Write;
    let bundle = image.join(TRUST_BUNDLE);
    if let Some(folder) = bundle.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&bundle)?;
    write!(file, "\n{}\n", pem.trim())
}

/// The environment a guest's commands get for its network, on every tier: with a relay, the proxy
/// at its loopback port for HTTP and HTTPS; with host ports, the ports and no proxy for the
/// loopback. A command's own environment comes after it and wins.
pub fn guest_network_env(relay: bool, proxy_port: u16, ports: &[u16]) -> Vec<(String, String)> {
    let mut env = vec![];
    if relay {
        let proxy = format!("http://127.0.0.1:{proxy_port}");
        env.push((
            "POET_SANDBOX_PROXY_PORT".to_string(),
            proxy_port.to_string(),
        ));
        for name in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy"] {
            env.push((name.to_string(), proxy.clone()));
        }
    }
    if !ports.is_empty() {
        let list: Vec<String> = ports.iter().map(u16::to_string).collect();
        env.push(("POET_SANDBOX_PORTS".to_string(), list.join(",")));
        // A granted port is reached directly at the guest's loopback, not through the relay.
        env.push(("no_proxy".to_string(), "127.0.0.1,localhost".to_string()));
        env.push(("NO_PROXY".to_string(), "127.0.0.1,localhost".to_string()));
    }
    env
}

/// A relay that is open. Dropping it closes it.
pub trait Relay {
    /// Whether the original enforcing endpoint is still present.
    fn available(&self) -> bool;

    /// The address the guest's requests come to: a Unix socket on the host.
    fn address(&self) -> &Path;

    /// The decisions taken so far, in the order they were taken.
    fn decisions(&self) -> Vec<Decision>;

    /// Closes the relay, waits for the requests in progress, and returns every decision.
    fn close(self: Box<Self>) -> Result<Vec<Decision>, Error>;

    /// The certificate, in PEM, of the authority the relay inspects HTTPS with, which the
    /// guest must trust; `None` for a relay that does not inspect.
    fn trust_anchor(&self) -> Option<String> {
        None
    }
}

/// The error an adapter gives when it cannot open a relay, from the system's error.
pub fn egress_failed(source: io::Error) -> Error {
    Error::EgressFailed(source)
}

#[cfg(test)]
mod network_env_tests {
    use super::*;

    #[test]
    fn a_certificate_is_added_to_the_bundle_after_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        trust_in(
            dir.path(),
            "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----",
        )
        .unwrap();
        trust_in(
            dir.path(),
            "-----BEGIN CERTIFICATE-----\nBBB\n-----END CERTIFICATE-----",
        )
        .unwrap();
        let both = std::fs::read_to_string(dir.path().join(TRUST_BUNDLE)).unwrap();
        assert!(both.find("AAA").unwrap() < both.find("BBB").unwrap());
    }

    #[test]
    fn the_network_env_names_the_proxy_and_the_ports() {
        let env = guest_network_env(true, 3128, &[8080, 9000]);
        let get = |n: &str| env.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        assert_eq!(get("POET_SANDBOX_PROXY_PORT"), Some("3128"));
        assert_eq!(get("HTTPS_PROXY"), Some("http://127.0.0.1:3128"));
        assert_eq!(get("POET_SANDBOX_PORTS"), Some("8080,9000"));
        assert_eq!(get("NO_PROXY"), Some("127.0.0.1,localhost"));
        assert!(guest_network_env(false, 3128, &[]).is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorCode;

    #[test]
    fn the_placeholder_keeps_its_form() {
        assert_eq!(placeholder_for("TOKEN"), "poet-sandbox-placeholder-TOKEN");
    }

    #[test]
    fn proxy_errors_keep_their_codes() {
        let code = |error: poet_proxy::Error| Error::from(error).code();
        assert_eq!(
            code(poet_proxy::Error::BadHost("x y".into())),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(poet_proxy::Error::BadSecretName("a-b".into())),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(poet_proxy::Error::SecretEmpty("A".into())),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(poet_proxy::Error::BindingOutsideHosts {
                secret: "A".into(),
                host: "h".into()
            }),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(poet_proxy::Error::SecretMissing { name: "A".into() }),
            ErrorCode::SecretMissing
        );
        assert!(matches!(
            Error::from(poet_proxy::Error::BadHost("x y".into())),
            Error::PolicyInvalid(PolicyProblem::BadHost(host)) if host == "x y"
        ));
    }
}

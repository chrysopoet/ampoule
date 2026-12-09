//! The network of a command's world (ADR 0002, ADR 0003): the ports that carry a guest's requests
//! and links. The rules that decide, the hosts a guest may reach and the secrets bound to hosts, are
//! spile's core, given here under their names (ADR 0073).

use std::io;
use std::path::{Path, PathBuf};

use crate::{Error, PolicyProblem};

pub use spile::{
    is_public, Decision, Host, HostRule, Secret, SecretBinding, Tunnel, PLAIN_PORT, TUNNEL_PORT,
};

/// The network rules of a world: which hosts it may reach, and which secrets go to which of them.
/// spile's [`spile::Rules`] (ADR 0073).
pub use spile::Rules as EgressRules;

/// What a guest's placeholder starts with (ADR 0002): `ampoule-placeholder-`, then the secret's name.
pub const PLACEHOLDER_PREFIX: &str = "ampoule-placeholder-";

/// The placeholder a guest holds in place of the secret `name` (ADR 0002). It is fixed, so it is
/// the same on every run, and holds nothing of the value.
pub fn placeholder_for(name: &str) -> String {
    spile::placeholder(PLACEHOLDER_PREFIX, name)
}

/// spile's errors, decided on by their identity, as this crate's codes (ADR 0073).
impl From<spile::Error> for Error {
    fn from(error: spile::Error) -> Error {
        match error {
            spile::Error::BadHost(host) => Error::PolicyInvalid(PolicyProblem::BadHost(host)),
            spile::Error::BadSecretName(name) => {
                Error::PolicyInvalid(PolicyProblem::BadSecretName(name))
            }
            spile::Error::SecretEmpty(name) => {
                Error::PolicyInvalid(PolicyProblem::SecretEmpty(name))
            }
            spile::Error::BindingOutsideHosts { secret, host } => {
                Error::PolicyInvalid(PolicyProblem::BindingOutsideHosts { secret, host })
            }
            spile::Error::SecretMissing { name } => Error::SecretMissing { name },
        }
    }
}

/// The port that carries a guest's requests. An adapter opens a relay for a world's rules; the guest
/// reaches it at the relay's address, and nothing else on the host.
pub trait Egress {
    /// Opens a relay that enforces `rules`. Fails with [`Error::EgressFailed`] when it cannot listen.
    fn open(&self, rules: &EgressRules) -> Result<Box<dyn Relay>, Error>;

    /// Opens a link to `port` on the host's `127.0.0.1` (ADR 0030). The core has decided the port
    /// is granted; the adapter only carries. Fails with [`Error::EgressFailed`] when it cannot
    /// listen.
    fn open_port(&self, port: u16) -> Result<Box<dyn PortLink>, Error>;

    /// Opens a link to the Unix socket `path` of the host (ADR 0047), connected when each of the
    /// guest's connections comes. The core has decided the socket is granted; the adapter only
    /// carries. Fails with [`Error::EgressFailed`] when it cannot listen.
    fn open_socket(&self, path: &Path) -> Result<Box<dyn PortLink>, Error>;
}

/// A link to a port of the host's loopback (ADR 0030), or to a socket of the host (ADR 0047): a Unix
/// socket whose every connection is carried there. Dropping it closes it.
pub trait PortLink: Send {
    /// The Unix socket the guest's connections come to.
    fn address(&self) -> &Path;
    /// Stops taking connections.
    fn close(self: Box<Self>);
}

/// A Unix socket of the host that a guest reaches at `127.0.0.1:port` (ADR 0047). Like a port, it
/// is a grant of everything that serves there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSocket {
    /// The socket, an absolute path.
    pub path: PathBuf,
    /// The guest's loopback port it is reached at.
    pub port: u16,
}

/// The guest's proxy port when the policy sets none (ADR 0033): the loopback port in the guest where
/// the agent takes HTTP and HTTPS requests to the relay. A host port may not be the proxy port.
pub const DEFAULT_PROXY_PORT: u16 = 27631;

/// A relay that is open. Dropping it closes it.
pub trait Relay {
    /// The address the guest's requests come to: a Unix socket on the host.
    fn address(&self) -> &Path;

    /// The decisions taken so far, in the order they were taken.
    fn decisions(&self) -> Vec<Decision>;

    /// Closes the relay, waits for the requests in progress, and returns every decision.
    fn close(self: Box<Self>) -> Result<Vec<Decision>, Error>;

    /// The certificate, in PEM, of the authority the relay inspects HTTPS with (ADR 0017), which the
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
mod tests {
    use super::*;
    use crate::ErrorCode;

    #[test]
    fn the_placeholder_keeps_its_form() {
        assert_eq!(placeholder_for("TOKEN"), "ampoule-placeholder-TOKEN");
    }

    #[test]
    fn spiles_errors_keep_their_codes() {
        let code = |error: spile::Error| Error::from(error).code();
        assert_eq!(
            code(spile::Error::BadHost("x y".into())),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(spile::Error::BadSecretName("a-b".into())),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(spile::Error::SecretEmpty("A".into())),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(spile::Error::BindingOutsideHosts {
                secret: "A".into(),
                host: "h".into()
            }),
            ErrorCode::PolicyInvalid
        );
        assert_eq!(
            code(spile::Error::SecretMissing { name: "A".into() }),
            ErrorCode::SecretMissing
        );
        assert!(matches!(
            Error::from(spile::Error::BadHost("x y".into())),
            Error::PolicyInvalid(PolicyProblem::BadHost(host)) if host == "x y"
        ));
    }
}

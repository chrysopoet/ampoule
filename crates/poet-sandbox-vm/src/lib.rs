//! The VM sandbox of poet-sandbox, composed: the policy found, the image fetched and the packs made ready,
//! the workspace held, and the real adapters put together, in the order a run needs them. The
//! command calls it, and so does another product, so both run the same composition. It decides
//! nothing the core decides: the policy's rules, a grant's checks and the changeset stay in
//! `poet-sandbox` and `poet-sandbox-policy`.
//!
//! Unix only, as the VM sandbox is; elsewhere only [`VmError`] is here.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

use std::fmt;
use std::path::{Path, PathBuf};

pub use poet_sandbox_policy::{
    Detected, GitRemote, HostReason, Proposal, ProposedHost, ProposedSecret, Transport,
};

/// The typed channel between a program on the host and a program in a guest, over a
/// host socket the session grants: [`Prepared::add_channel`] grants a listener's socket.
pub use poet_sandbox_channel as channel;

#[cfg(unix)]
mod compose;
#[cfg(unix)]
pub mod effects;
#[cfg(unix)]
mod read;
#[cfg(unix)]
pub mod review;
#[cfg(unix)]
pub use read::{Read, ReadReport, Refused};
mod secrets;
#[cfg(unix)]
mod seeds;

pub use secrets::{system_store, Secrets};

#[cfg(unix)]
pub use seeds::{MadeSeed, SeedInfo, Seeds};

#[cfg(unix)]
pub use compose::{Event, Prepared, Vm, VmSession, ROOT_LOCK};
#[cfg(unix)]
pub use poet_sandbox_clone::LayerKept;

/// What went wrong, with a code a caller matches. It names no flag and no command: a command adds
/// what to do next.
#[derive(Debug)]
pub enum VmError {
    /// The sandbox refused or failed. Its code is the sandbox's.
    Sandbox(poet_sandbox::Error),
    /// A location could not be found or used. Its code is the locations crate's.
    Data(poet_sandbox_data::DataError),
    /// A toolchain pack could not be named, installed, kept or checked. Its code is
    /// `poet-sandbox-packs`'s.
    Toolchain(poet_sandbox_packs::PackError),
    /// The receipt key could not be used. Its code is the receipt crate's.
    Receipt(poet_sandbox_receipt::Error),
    /// The secret store refused, or this system has none yet. Its code is the store's.
    Secrets(poet_sandbox_secrets::SecretError),
    /// A policy is already at this path, so it is not written: `policy_exists`.
    PolicyExists(PathBuf),
}

impl VmError {
    /// The error's identity, as `poet-sandbox schema` lists it. Callers decide on it, never on the text.
    pub fn code(&self) -> &'static str {
        match self {
            VmError::Sandbox(error) => error.code().as_str(),
            VmError::Data(error) => error.code(),
            VmError::Toolchain(error) => error.code(),
            VmError::Receipt(error) => error.code(),
            VmError::Secrets(error) => error.code(),
            VmError::PolicyExists(_) => "policy_exists",
        }
    }
}

impl fmt::Display for VmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VmError::Sandbox(error) => write!(f, "{error}"),
            VmError::Data(error) => write!(f, "{error}"),
            VmError::Toolchain(error) => write!(f, "{error}"),
            VmError::Receipt(error) => write!(f, "{error}"),
            VmError::Secrets(error) => write!(f, "{error}"),
            VmError::PolicyExists(path) => write!(f, "a policy is already at {}", path.display()),
        }
    }
}

impl std::error::Error for VmError {}

impl From<poet_sandbox::Error> for VmError {
    fn from(error: poet_sandbox::Error) -> VmError {
        VmError::Sandbox(error)
    }
}

impl From<poet_sandbox_data::DataError> for VmError {
    fn from(error: poet_sandbox_data::DataError) -> VmError {
        VmError::Data(error)
    }
}

impl From<poet_sandbox_packs::PackError> for VmError {
    fn from(error: poet_sandbox_packs::PackError) -> VmError {
        VmError::Toolchain(error)
    }
}

impl From<poet_sandbox_receipt::Error> for VmError {
    fn from(error: poet_sandbox_receipt::Error) -> VmError {
        match error {
            // A store's refusal keeps its own identity, whoever asked the store.
            poet_sandbox_receipt::Error::Store(error) => VmError::Secrets(error),
            other => VmError::Receipt(other),
        }
    }
}

impl From<poet_sandbox_secrets::SecretError> for VmError {
    fn from(error: poet_sandbox_secrets::SecretError) -> VmError {
        VmError::Secrets(error)
    }
}

/// What a first policy of the project at `project` would hold: its toolchains, from its marker
/// files, and the registry and git hosts and the git token it would propose, not allowed.
pub fn propose_policy(project: &Path) -> Result<Proposal, VmError> {
    Ok(poet_sandbox_policy::propose(project))
}

/// Writes the first policy of the project at `project` at `path`: the default policy with what
/// [`propose_policy`] finds, and the hosts and the git token written commented out. Nothing is
/// fetched: each pack is installed and locked beside the policy the first time a run needs it. Refused
/// with [`VmError::PolicyExists`] when a file is at `path`; an existing file is never changed.
/// Returns what it proposed.
pub fn init_policy(path: &Path, project: &Path) -> Result<Proposal, VmError> {
    let data = |error: std::io::Error| VmError::Data(poet_sandbox_data::DataError::Io(error));
    if path.exists() {
        return Err(VmError::PolicyExists(path.to_path_buf()));
    }
    let proposal = poet_sandbox_policy::propose(project);
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let text = poet_sandbox_policy::proposed_text(processors, &proposal);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(data)?;
    }
    // Written beside its place and linked in, which fails when a file got there meanwhile, so an
    // interruption leaves no half a file and a file written by someone else is never replaced.
    let beside = path.with_extension("toml.tmp");
    std::fs::write(&beside, text).map_err(data)?;
    let linked = std::fs::hard_link(&beside, path);
    let _ = std::fs::remove_file(&beside);
    match linked {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(VmError::PolicyExists(path.to_path_buf()))
        }
        Err(error) => return Err(data(error)),
    }
    Ok(proposal)
}

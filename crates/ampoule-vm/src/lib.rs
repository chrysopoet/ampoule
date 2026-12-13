//! The VM sandbox of ampoule, composed (ADR 0049): the policy found, the image and the packs fetched,
//! the workspace held, and the real adapters put together, in the order a run needs them. The
//! command calls it, and so does another product, so both run the same composition. It decides
//! nothing the core decides: the policy's rules, a grant's checks and the changeset stay in
//! `ampoule-sandbox` and `ampoule-policy`.
//!
//! Unix only, as the VM sandbox is (ADR k5dm); elsewhere only [`VmError`] is here.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fmt;
use std::path::{Path, PathBuf};

pub use ampoule_policy::{
    Detected, GitRemote, HostReason, Proposal, ProposedHost, ProposedSecret, Transport,
};

/// The typed channel between a program on the host and a program in a guest (ADR 0068), over a
/// host socket the session grants: [`Prepared::add_channel`] grants a listener's socket.
pub use ampoule_channel as channel;

#[cfg(unix)]
mod compose;
mod secrets;

pub use secrets::{system_store, Secrets};

#[cfg(unix)]
pub use compose::{Event, Prepared, Vm, VmSession};

/// What went wrong, with a code a caller matches. It names no flag and no command: a command adds
/// what to do next.
#[derive(Debug)]
pub enum VmError {
    /// The sandbox refused or failed. Its code is the sandbox's.
    Sandbox(ampoule_sandbox::Error),
    /// A location could not be found or used. Its code is the locations crate's.
    Data(ampoule_data::DataError),
    /// A toolchain pack could not be found, fetched or checked. Its code is the toolchain crate's.
    Toolchain(ampoule_toolchain::ToolchainError),
    /// The receipt key could not be used. Its code is the receipt crate's.
    Receipt(ampoule_receipt::Error),
    /// The secret store refused, or this system has none yet (ADR 0066). Its code is the store's.
    Secrets(ampoule_secrets::SecretError),
    /// A policy is already at this path, so it is not written (ADR 0048): `policy_exists`.
    PolicyExists(PathBuf),
}

impl VmError {
    /// The error's identity, as `ampoule schema` lists it. Callers decide on it, never on the text.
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

impl From<ampoule_sandbox::Error> for VmError {
    fn from(error: ampoule_sandbox::Error) -> VmError {
        VmError::Sandbox(error)
    }
}

impl From<ampoule_data::DataError> for VmError {
    fn from(error: ampoule_data::DataError) -> VmError {
        VmError::Data(error)
    }
}

impl From<ampoule_toolchain::ToolchainError> for VmError {
    fn from(error: ampoule_toolchain::ToolchainError) -> VmError {
        VmError::Toolchain(error)
    }
}

impl From<ampoule_receipt::Error> for VmError {
    fn from(error: ampoule_receipt::Error) -> VmError {
        match error {
            // A store's refusal keeps its own identity, whoever asked the store.
            ampoule_receipt::Error::Store(error) => VmError::Secrets(error),
            other => VmError::Receipt(other),
        }
    }
}

impl From<ampoule_secrets::SecretError> for VmError {
    fn from(error: ampoule_secrets::SecretError) -> VmError {
        VmError::Secrets(error)
    }
}

/// What a first policy of the project at `project` would hold (ADR 0051, ADR 0067): its toolchains,
/// from its marker files, that this build's catalog has for this machine's architecture, and the
/// registry and git hosts and the git token it would propose, not allowed.
pub fn propose_policy(project: &Path) -> Result<Proposal, VmError> {
    let catalog = ampoule_toolchain::Catalog::builtin()?;
    Ok(ampoule_policy::propose(
        project,
        &catalog,
        std::env::consts::ARCH,
    ))
}

/// Writes the first policy of the project at `project` at `path` (ADR 0048, ADR 0051, ADR 0067):
/// the default policy with what [`propose_policy`] finds, the packs locked beside it from the
/// catalog, without the network, and the hosts and the git token written commented out. Refused
/// with [`VmError::PolicyExists`] when a file is at `path`; an existing file is never changed.
/// Returns what it proposed.
pub fn init_policy(path: &Path, project: &Path) -> Result<Proposal, VmError> {
    let data = |error: std::io::Error| VmError::Data(ampoule_data::DataError::Io(error));
    if path.exists() {
        return Err(VmError::PolicyExists(path.to_path_buf()));
    }
    let catalog = ampoule_toolchain::Catalog::builtin()?;
    let arch = std::env::consts::ARCH;
    let proposal = ampoule_policy::propose(project, &catalog, arch);
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let text = ampoule_policy::proposed_text(arch, processors, &proposal)?;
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
    let lock = ampoule_toolchain::lock_path(path);
    for d in &proposal.toolchains {
        let reference = ampoule_toolchain::ToolchainRef {
            tool: d.tool.clone(),
            version: d.version.clone(),
        };
        ampoule_toolchain::add_to_lock(&lock, catalog.find(&reference, arch)?)?;
    }
    Ok(proposal)
}

//! The VM sandbox of ampoule, composed (ADR 0056): the policy found, the image and the packs fetched,
//! the workspace held, and the real adapters put together, in the order a run needs them. The
//! command calls it, and so does another product, so both run the same composition. It decides
//! nothing the core decides: the policy's rules, a grant's checks and the changeset stay in
//! `ampoule-sandbox` and `ampoule-policy`.
//!
//! Unix only, as the VM sandbox is (ADR 0005); elsewhere only [`VmError`] is here.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fmt;

#[cfg(unix)]
mod compose;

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
}

impl VmError {
    /// The error's identity, as `ampoule schema` lists it. Callers decide on it, never on the text.
    pub fn code(&self) -> &'static str {
        match self {
            VmError::Sandbox(error) => error.code().as_str(),
            VmError::Data(error) => error.code(),
            VmError::Toolchain(error) => error.code(),
            VmError::Receipt(error) => error.code(),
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
        VmError::Receipt(error)
    }
}

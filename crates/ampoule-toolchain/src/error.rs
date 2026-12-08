//! What went wrong with a toolchain pack. Each outcome has its own code, which callers match.

use std::fmt;
use std::io;

/// What went wrong with a pack. A library says what happened and carries no flag or command.
#[derive(Debug)]
pub enum ToolchainError {
    /// The catalog has no pack of this tool and version for this architecture. Nothing was fetched.
    Unknown {
        /// The reference, as `TOOL@VERSION`, or the text that is not one.
        reference: String,
        /// The architecture asked for.
        arch: String,
    },
    /// A download failed.
    FetchFailed {
        /// What was fetched.
        url: String,
        /// Why.
        source: io::Error,
    },
    /// A download, or a pack's tree, is not what the catalog says. Nothing was kept.
    Mismatch {
        /// The download's URL, or the pack's folder.
        what: String,
        /// The digest the catalog gives.
        expected: String,
        /// The digest found.
        found: String,
    },
    /// An archive has an entry that a pack may not have: an absolute path, a `..`, a link that
    /// leaves the pack, or something that is not a file, a folder or a link.
    Invalid {
        /// The entry, and why it is refused.
        detail: String,
    },
    /// The store of packs could not be read or written.
    StoreFailed(io::Error),
    /// The command was interrupted while a pack's disk image was written. Nothing was kept (ADR 0056).
    Interrupted,
    /// A catalog line cannot be read.
    CatalogInvalid {
        /// The line's number, from 1.
        line: usize,
        /// Why.
        reason: String,
    },
    /// The lock has a row for a pack of the catalog that this build ships, and the row is not the
    /// shipped one (ADR 0036): a reviewed row is never replaced by a resolved one.
    LockConflict {
        /// The pack, as `TOOL@VERSION`.
        reference: String,
        /// Its architecture.
        arch: String,
    },
}

impl ToolchainError {
    /// The error's stable code.
    pub fn code(&self) -> &'static str {
        match self {
            ToolchainError::Unknown { .. } => "toolchain_unknown",
            ToolchainError::FetchFailed { .. } => "toolchain_fetch_failed",
            ToolchainError::Mismatch { .. } => "toolchain_mismatch",
            ToolchainError::Invalid { .. } => "toolchain_invalid",
            ToolchainError::StoreFailed(_) => "toolchain_store_failed",
            ToolchainError::Interrupted => "toolchain_interrupted",
            ToolchainError::CatalogInvalid { .. } => "toolchain_catalog_invalid",
            ToolchainError::LockConflict { .. } => "toolchain_lock_conflict",
        }
    }

    /// Every code an error of this crate can carry.
    pub const CODES: &'static [&'static str] = &[
        "toolchain_unknown",
        "toolchain_fetch_failed",
        "toolchain_mismatch",
        "toolchain_invalid",
        "toolchain_store_failed",
        "toolchain_interrupted",
        "toolchain_catalog_invalid",
        "toolchain_lock_conflict",
    ];
}

impl fmt::Display for ToolchainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolchainError::Unknown { reference, arch } => {
                write!(f, "the catalog has no toolchain '{reference}' for {arch}")
            }
            ToolchainError::FetchFailed { url, source } => {
                write!(f, "{url} could not be fetched ({source})")
            }
            ToolchainError::Mismatch {
                what,
                expected,
                found,
            } => write!(
                f,
                "{what} is not what the catalog says: its digest is {found}, not {expected}"
            ),
            ToolchainError::Invalid { detail } => {
                write!(f, "the archive has an entry a pack may not have: {detail}")
            }
            ToolchainError::StoreFailed(source) => {
                write!(f, "the store of toolchains failed ({source})")
            }
            ToolchainError::Interrupted => {
                write!(f, "the command was interrupted while a toolchain's disk image was written; nothing was kept")
            }
            ToolchainError::CatalogInvalid { line, reason } => {
                write!(f, "line {line} of the catalog cannot be read: {reason}")
            }
            ToolchainError::LockConflict { reference, arch } => write!(
                f,
                "the lock has a row for {reference} on {arch} that is not the reviewed one"
            ),
        }
    }
}

impl std::error::Error for ToolchainError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ToolchainError::FetchFailed { source, .. } => Some(source),
            ToolchainError::StoreFailed(source) => Some(source),
            _ => None,
        }
    }
}

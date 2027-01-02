//! Toolchain and userland packs for the poet-sandbox VM sandbox (ADRs cz6e, ku5f): detects project
//! toolchain needs, plans pinned installations for Rust, Node, Go, Python and the Linux userland,
//! locks packs by digest beside the policy, and keeps them on this machine as read-only disk
//! images that a guest mounts at `/toolchains/<kind>`.
//!
//! ```no_run
//! use poet_sandbox_packs::{PackRef, Packs};
//! # fn world() -> Box<dyn poet_sandbox_packs::InstallWorld> { unimplemented!() }
//! let packs = Packs::new("/home/me/.chrysopoet/poet-sandbox/toolchains");
//! let reference = PackRef::parse("node@26.14.0")?;
//! let lock = std::path::Path::new("/home/me/project/poet-sandbox.lock");
//! let ready = packs.ensure(
//!     &reference,
//!     Some(lock),
//!     Some(&*world()),
//!     &poet_sandbox_image::LayerWriter,
//!     &|line| eprintln!("{line}"),
//! )?;
//! println!("{} at {}", ready.image.display(), ready.mount().guest_path());
//! # Ok::<(), poet_sandbox_packs::PackError>(())
//! ```
#![warn(missing_docs)]

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub mod apk;
pub mod bootstrap;
mod case;
pub mod core;
pub mod fs;
pub mod go;
pub mod host;
mod lock_file;
pub mod node;
mod packs_store;
pub mod python;
pub mod rust;
mod scripts;
pub mod store;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

pub use case::{preview_mount, CaseFolder, Hdiutil, MountStatus};
pub use core::{
    check, check_named, default_hosts, ensure, ensure_with_progress, exact_version, explain,
    from_hex, goproxy_hosts, hex, install_pack, needs, pin_of, registry_files, registry_hosts,
    review_unused, unused, Digest, EnsureError, Ensured, Field, Host, HostFolder, InstallError,
    InstallWorld, Installer, Kept, Kind, Lock, LockError, LockedPack, Marker, Need, NoHost, Pack,
    Pin, Plan, PlanError, ProjectFiles, Read, Recovery, RegistryError, Selection, Stage, Store,
    StoreError, UnusedReview, FORMAT, MAX_LOCK_BYTES, MAX_STDERR_BYTES, SHARED_MARKERS,
};
pub use lock_file::{add_to_lock, lock_path, read_lock};
pub use packs_store::{PackCheck, Packs, ReadyPack};

/// The version of the userland installer pins: the day its set of packages was pinned.
pub use apk::VERSION as USERLAND_VERSION;

/// The pattern of a pack's reference, `KIND@VERSION`, for a schema: a served kind and an exact
/// version, or the userland's dated version.
pub const REFERENCE_PATTERN: &str =
    r"^(rust|node|go|python)@[0-9]+\.[0-9]+\.[0-9]+$|^userland@[0-9]{4}\.[0-9]{2}\.[0-9]{2}$";

/// The kinds a policy may name, in order.
pub const KINDS: &[Kind] = &[
    Kind::Rust,
    Kind::Node,
    Kind::Go,
    Kind::Python,
    Kind::Userland,
];

/// A pack as a policy names it: `KIND@VERSION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRef {
    /// The kind of toolchain.
    pub kind: Kind,
    /// Its exact version.
    pub version: String,
}

impl PackRef {
    /// Reads `KIND@VERSION`. An unknown kind, or a version that is not exact, is
    /// [`PackError::Unknown`].
    pub fn parse(text: &str) -> Result<PackRef, PackError> {
        let unknown = |reason: &str| PackError::Unknown {
            reference: text.to_string(),
            reason: reason.to_string(),
        };
        let (kind, version) = text
            .split_once('@')
            .ok_or_else(|| unknown("a pack is named KIND@VERSION"))?;
        let kind = kind_of(kind).ok_or_else(|| unknown("no such kind"))?;
        let exact = match kind {
            Kind::Userland => {
                let parts: Vec<&str> = version.split('.').collect();
                parts.len() == 3
                    && [4, 2, 2]
                        .iter()
                        .zip(&parts)
                        .all(|(n, p)| p.len() == *n && p.bytes().all(|b| b.is_ascii_digit()))
            }
            _ => core::exact_version(version).as_deref() == Some(version),
        };
        if !exact {
            return Err(unknown("the version is not exact"));
        }
        Ok(PackRef {
            kind,
            version: version.to_string(),
        })
    }

    /// The text a policy names it by.
    pub fn text(&self) -> String {
        format!("{}@{}", self.kind.name(), self.version)
    }
}

impl fmt::Display for PackRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

/// The kind named `name`, if served.
pub fn kind_of(name: &str) -> Option<Kind> {
    KINDS.iter().copied().find(|kind| kind.name() == name)
}

/// The installer of `kind`.
pub fn installer(kind: Kind) -> Box<dyn Installer> {
    match kind {
        Kind::Rust => Box::new(rust::RustInstaller),
        Kind::Node => Box::new(node::NodeInstaller),
        Kind::Go => Box::new(go::GoInstaller),
        Kind::Python => Box::new(python::PythonInstaller),
        Kind::Userland => Box::new(apk::ApkInstaller),
    }
}

/// The folders of a pack, relative to where it is mounted, that go on a command's `PATH`, in order.
/// The userland's are poet-sandbox's own scripts for its compiler ([`scripts`]), not its `usr/bin`,
/// whose programs need the userland's libraries.
pub fn bins(kind: Kind, version: &str, arch: &str) -> Vec<String> {
    match kind {
        Kind::Rust => vec![format!(
            "rustup/toolchains/{version}-{arch}-unknown-linux-gnu/bin"
        )],
        Kind::Node => vec!["bin".to_string()],
        Kind::Go => vec!["go/bin".to_string()],
        Kind::Python => vec!["python/bin".to_string()],
        Kind::Userland => vec![scripts::BIN.to_string()],
    }
}

/// Why a pack is not ready. Each case is a constant identity, from [`PackError::code`].
#[derive(Debug)]
pub enum PackError {
    /// The reference is not a served pack: not `KIND@VERSION`, an unknown kind, or a version its
    /// installer refuses.
    Unknown {
        /// The reference as given.
        reference: String,
        /// Why, for a person.
        reason: String,
    },
    /// The install world did not install it. `cause` is the identity of the failure.
    InstallFailed {
        /// The pack.
        reference: String,
        /// What the world said: refused, timed out, failed with its standard error, or unavailable.
        cause: InstallError,
    },
    /// The pack is not kept and no install world was given to build it.
    NoInstallWorld {
        /// The pack.
        reference: String,
    },
    /// Matching images exist but no workspace pin selects one.
    NotLocked {
        /// The pack.
        reference: String,
    },
    /// The pack built, or the image kept, is not the one pinned.
    Mismatch {
        /// What was checked.
        what: String,
        /// The digest pinned.
        expected: String,
        /// The digest found.
        found: String,
    },
    /// The lock beside the policy cannot be read as a valid pack lock.
    LockInvalid {
        /// The lock file.
        path: PathBuf,
        /// The identity of the fault.
        cause: LockError,
    },
    /// No folder that tells apart names differing only in case could be made, which the pack needs.
    CaseUnavailable {
        /// Why, for a person.
        detail: String,
    },
    /// The machine's disk or pack store failed.
    StoreFailed(io::Error),
    /// The interruption flag was set while a pack's image was written.
    Interrupted,
}

impl PackError {
    /// Every code [`PackError::code`] gives.
    pub const CODES: &'static [&'static str] = &[
        "toolchain_unknown",
        "toolchain_install_failed",
        "toolchain_no_install_world",
        "toolchain_not_locked",
        "toolchain_mismatch",
        "toolchain_lock_invalid",
        "toolchain_case_unavailable",
        "toolchain_store_failed",
        "interrupted",
    ];

    /// The constant identity of the error.
    pub fn code(&self) -> &'static str {
        match self {
            PackError::Unknown { .. } => "toolchain_unknown",
            PackError::InstallFailed { .. } => "toolchain_install_failed",
            PackError::NoInstallWorld { .. } => "toolchain_no_install_world",
            PackError::NotLocked { .. } => "toolchain_not_locked",
            PackError::Mismatch { .. } => "toolchain_mismatch",
            PackError::LockInvalid { .. } => "toolchain_lock_invalid",
            PackError::CaseUnavailable { .. } => "toolchain_case_unavailable",
            PackError::StoreFailed(_) => "toolchain_store_failed",
            PackError::Interrupted => "interrupted",
        }
    }
}

fn install_cause(cause: &InstallError) -> String {
    match cause {
        InstallError::Refused => "the installer reached a host its plan does not allow".to_string(),
        InstallError::TimedOut => "the installer did not finish in time".to_string(),
        InstallError::Failed { exit, stderr } if stderr.trim().is_empty() => {
            format!("the installer exited with {exit}")
        }
        InstallError::Failed { exit, stderr } => format!(
            "the installer exited with {exit}: {}",
            stderr.trim().lines().last().unwrap_or_default()
        ),
        InstallError::Unavailable { detail } => {
            format!("the install world could not run: {detail}")
        }
    }
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackError::Unknown { reference, reason } => {
                write!(f, "{reference} is no pack poet-sandbox-packs serves: {reason}")
            }
            PackError::InstallFailed { reference, cause } => {
                write!(f, "{reference} was not installed: {}", install_cause(cause))
            }
            PackError::NoInstallWorld { reference } => write!(
                f,
                "{reference} is not kept on this machine, and nothing was given to install it"
            ),
            PackError::NotLocked { reference } => write!(
                f,
                "{reference} is kept but not locked for this workspace. Use a policy file and run poet-sandbox toolchain lock --policy FILE {reference}"
            ),
            PackError::Mismatch {
                what,
                expected,
                found,
            } => write!(f, "{what} is {found}, and {expected} is pinned"),
            PackError::LockInvalid { path, cause } => {
                write!(f, "the lock {} is not valid: {cause:?}", path.display())
            }
            PackError::CaseUnavailable { detail } => write!(
                f,
                "no folder that tells names apart by case could be made: {detail}"
            ),
            PackError::StoreFailed(source) => write!(f, "the packs could not be kept: {source}"),
            PackError::Interrupted => f.write_str("interrupted"),
        }
    }
}

impl std::error::Error for PackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PackError::StoreFailed(source) => Some(source),
            _ => None,
        }
    }
}

/// The folder a pack of `kind` is installed and written in, under `work`: one that tells apart
/// names differing only in case when the kind's installer needs it, on a disk image kept in
/// `images` when `work` does not.
fn work_folder(
    work: &Path,
    images: &Path,
    kind: Kind,
    hdiutil: &Hdiutil,
) -> Result<CaseFolder, PackError> {
    if installer(kind).needs_case() {
        CaseFolder::make(work, images, hdiutil)
    } else {
        CaseFolder::plain(work)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_is_a_served_kind_at_an_exact_version() {
        let rust = PackRef::parse("rust@1.100.1").unwrap();
        assert_eq!((rust.kind, rust.version.as_str()), (Kind::Rust, "1.100.1"));
        assert_eq!(rust.text(), "rust@1.100.1");
        assert_eq!(
            PackRef::parse("userland@2026.12.14").unwrap().kind,
            Kind::Userland
        );
        for bad in [
            "rust",
            "rust@1.100",
            "rust@stable",
            "rust@v1.100.1",
            "gcc@16.2.0",
            "zig@0.13.0",
            "userland@2026.1.14",
            "node@26.14.0; rm -rf /",
        ] {
            assert_eq!(
                PackRef::parse(bad).unwrap_err().code(),
                "toolchain_unknown",
                "{bad}"
            );
        }
    }

    #[test]
    fn the_schema_pattern_takes_what_the_parser_takes() {
        // A small matcher for the pattern's two alternatives, so no regex crate is needed.
        fn matches(text: &str) -> bool {
            let Some((kind, version)) = text.split_once('@') else {
                return false;
            };
            let digits = |p: &str, n: Option<usize>| {
                !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && n.is_none_or(|n| p.len() == n)
            };
            let parts: Vec<&str> = version.split('.').collect();
            match kind {
                "rust" | "node" | "go" | "python" => {
                    parts.len() == 3 && parts.iter().all(|p| digits(p, None))
                }
                "userland" => {
                    parts.len() == 3
                        && digits(parts[0], Some(4))
                        && digits(parts[1], Some(2))
                        && digits(parts[2], Some(2))
                }
                _ => false,
            }
        }
        assert!(REFERENCE_PATTERN.contains("rust|node|go|python"));
        for text in [
            "rust@1.100.1",
            "go@1.27.4",
            "userland@2026.12.14",
            "rust@1.100",
            "gcc@16.2.0",
            "python@3.13.1",
        ] {
            assert_eq!(matches(text), PackRef::parse(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn each_kind_has_its_installer_and_its_bin_folders() {
        for kind in KINDS {
            assert_eq!(installer(*kind).kind(), *kind);
            assert!(!bins(*kind, "1.0.0", "aarch64").is_empty());
        }
        assert_eq!(
            bins(Kind::Rust, "1.100.1", "aarch64"),
            ["rustup/toolchains/1.100.1-aarch64-unknown-linux-gnu/bin"]
        );
        assert_eq!(bins(Kind::Go, "1.27.4", "aarch64"), ["go/bin"]);
    }

    #[test]
    fn every_code_is_listed_once_and_install_failures_keep_their_cause() {
        let mut codes = PackError::CODES.to_vec();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), PackError::CODES.len());
        let error = PackError::InstallFailed {
            reference: "node@26.14.0".into(),
            cause: InstallError::failed(3, b"downloading\nchecksum differs\n"),
        };
        assert_eq!(error.code(), "toolchain_install_failed");
        assert!(error
            .to_string()
            .ends_with("exited with 3: checksum differs"));
    }
}

//! The process-VM tier of poet-sandbox's machine port (ADR nbn5): [`BelljarMachine`] boots a guest whose
//! commands each run in `poet-vm`'s process VM, with no guest kernel.
//!
//! `poet-vm` needs one process for each VM and the hypervisor entitlement, so a guest is a
//! **runner**, the binary `poet-sandbox-vm-runner` of this crate, which the caller's
//! [`Program`](poet_proc::Program) starts as a service. At its start the runner packs the world's
//! root folder, its grants, its disks' contents and a layer's overlay into one snapshot image
//! ([`compose`]). Each command is one `poet-vm` run over that image, with a new layer; when it ends,
//! the layer's changes are written to the folders they belong to ([`apply`]), and the image is
//! packed again before the next command. The runner answers in a frame of its own ([`protocol`]).
//!
//! What `poet-vm` cannot answer once a command runs, a system call or a clone of a command with more
//! than one thread, is `tier_unsupported` with the feature.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

pub mod apply;
pub mod command;
pub mod compose;
pub mod protocol;
#[cfg(unix)]
pub mod runner;
#[cfg(unix)]
pub mod seed;
#[cfg(unix)]
pub mod terminal;
pub mod wake;

pub use protocol::{
    ReadAheadRange, ReadAheadTarget, DEFAULT_MAX_PARALLEL_READ_AHEAD,
    DEFAULT_READ_AHEAD_MAX_GAP_BYTES,
};

#[cfg(unix)]
mod machine;
#[cfg(unix)]
pub use machine::BelljarMachine;

#[cfg(not(unix))]
mod unsupported;
#[cfg(not(unix))]
pub use unsupported::BelljarMachine;

use poet_sandbox::{Error, TierFeature};

/// The tier's name, as `tier_unsupported` carries it.
pub const TIER: &str = "belljar";

/// The same recovery steps for a missing runner at preflight and at spawn.
pub fn missing_runner(path: &std::path::Path) -> String {
    let signing = if cfg!(target_os = "macos") {
        " Sign it with `codesign -s - -f --entitlements \
         crates/poet-sandbox-engine/hypervisor.entitlements target/debug/poet-sandbox-vm-runner`."
    } else {
        ""
    };
    format!(
        "the runner {} was not found. In the poet-sandbox checkout run \
         `cargo build --locked -p poet-sandbox-engine --bin poet-sandbox-vm-runner`.\
         {signing} Place the built runner at the expected path",
        path.display()
    )
}

/// The build a guest of this tier reports to the start checks.
pub fn build() -> String {
    format!("poet-sandbox-engine {}", env!("CARGO_PKG_VERSION"))
}

/// The error for a feature the tier cannot give.
pub fn refused(feature: TierFeature) -> Error {
    Error::TierUnsupported {
        tier: TIER,
        feature,
    }
}

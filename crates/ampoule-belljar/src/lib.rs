//! The belljar tier of ampoule's machine port (ADR nbn5): [`BelljarMachine`] boots a guest whose
//! commands each run in belljar's process VM, with no guest kernel.
//!
//! belljar needs one process for each VM and the hypervisor entitlement, so a guest is a
//! **runner**, the binary `ampoule-belljar-runner` of this crate, which the caller's
//! [`Program`](sequester::Program) starts as a service. At its start the runner packs the world's
//! root folder, its grants, its disks' contents and a layer's overlay into one carboy image
//! ([`compose`]). Each command is one belljar run over that image, with a new layer; when it ends,
//! the layer's changes are written to the folders they belong to ([`apply`]), and the image is
//! packed again before the next command. The runner answers in a frame of its own ([`protocol`]).
//!
//! What belljar cannot answer once a command runs, a system call or a clone of a command with more
//! than one thread, is `tier_unsupported` with the feature.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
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

#[cfg(unix)]
mod machine;
#[cfg(unix)]
pub use machine::BelljarMachine;

#[cfg(not(unix))]
mod unsupported;
#[cfg(not(unix))]
pub use unsupported::BelljarMachine;

use ampoule_sandbox::{Error, TierFeature};

/// The tier's name, as `tier_unsupported` carries it.
pub const TIER: &str = "belljar";

/// The same recovery steps for a missing runner at preflight and at spawn.
pub fn missing_runner(path: &std::path::Path) -> String {
    let signing = if cfg!(target_os = "macos") {
        " Sign it with `codesign -s - -f --entitlements \
         crates/ampoule-belljar/hypervisor.entitlements target/debug/ampoule-belljar-runner`."
    } else {
        ""
    };
    format!(
        "the runner {} was not found. In the Ampoule checkout run \
         `cargo build --locked -p ampoule-belljar --bin ampoule-belljar-runner`.\
         {signing} Place the built runner at the expected path",
        path.display()
    )
}

/// The build a guest of this tier reports to the start checks.
pub fn build() -> String {
    format!("ampoule-belljar {}", env!("CARGO_PKG_VERSION"))
}

/// The error for a feature the tier cannot give.
pub fn refused(feature: TierFeature) -> Error {
    Error::TierUnsupported {
        tier: TIER,
        feature,
    }
}

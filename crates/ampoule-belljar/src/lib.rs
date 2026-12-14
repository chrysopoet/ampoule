//! The belljar tier of ampoule's machine port (ADR nbn5): [`BelljarMachine`] boots a guest whose
//! commands each run in belljar's process VM, with no guest kernel.
//!
//! belljar needs one process for each VM and the hypervisor entitlement, so a guest is a
//! **runner**, the binary `ampoule-belljar-runner` of this crate, which the caller's
//! [`Program`](sequester::Program) starts as a service. At its start the runner packs the world's
//! root folder, its grants and its disks' contents into one carboy image ([`compose`]). Each command is one belljar run
//! over that image through the image's `/bin/sh` ([`command`]), with a new layer; when it ends, the
//! layer's changes are written to the folders they belong to ([`apply`]), and the image is packed
//! again before the next command. The runner answers in a frame of its own ([`protocol`]).
//!
//! What belljar cannot give a world (a relay, host ports, an overlay, a trust certificate, a
//! terminal) is refused with `tier_unsupported` and the feature, before anything runs.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

pub mod apply;
pub mod command;
pub mod compose;
pub mod protocol;
#[cfg(unix)]
pub mod runner;

#[cfg(unix)]
mod machine;
#[cfg(unix)]
pub use machine::BelljarMachine;

#[cfg(not(unix))]
mod unsupported;
#[cfg(not(unix))]
pub use unsupported::BelljarMachine;

use ampoule_sandbox::{Error, TierFeature, World};

/// The tier's name, as `tier_unsupported` carries it.
pub const TIER: &str = "belljar";

/// The build a guest of this tier reports to the start checks.
pub fn build() -> String {
    format!("ampoule-belljar {}", env!("CARGO_PKG_VERSION"))
}

/// What of `world` the tier cannot give, if anything: the first of the relay, host ports, an
/// overlay and a trust certificate that the world asks for. A disk is given: its carboy image's
/// contents are packed into the world's image at its guest path (ADR kk9u).
pub fn unsupported(world: &World) -> Option<TierFeature> {
    if world.relay.is_some() {
        Some(TierFeature::Network)
    } else if !world.ports.is_empty() {
        Some(TierFeature::HostPorts)
    } else if world.overlay.is_some() {
        Some(TierFeature::Overlay)
    } else if world.trust.is_some() {
        Some(TierFeature::Trust)
    } else {
        None
    }
}

/// The error for a feature the tier cannot give.
pub fn refused(feature: TierFeature) -> Error {
    Error::TierUnsupported {
        tier: TIER,
        feature,
    }
}

//! Which tier a sandbox session runs on (ADR kk9u): the microVM, or the belljar tier when the
//! world asks for nothing that tier lacks. The rule is here, so every caller gets the same answer.

use crate::{Cloner, Error, Machine, Request, TierFeature};

/// A tier of the machine port: what boots a session's guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// A Linux guest in a microVM, with its own kernel.
    MicroVm,
    /// belljar's process VM, with no guest kernel (ADR nbn5).
    Belljar,
}

impl Tier {
    /// The tier's stable name, as `tier_unsupported` and a caller's setting carry it.
    pub fn name(self) -> &'static str {
        match self {
            Tier::MicroVm => "microvm",
            Tier::Belljar => "belljar",
        }
    }

    /// The tier of the name [`Tier::name`] gives, if any.
    pub fn parse(name: &str) -> Option<Tier> {
        [Tier::MicroVm, Tier::Belljar]
            .into_iter()
            .find(|tier| tier.name() == name)
    }
}

/// How a request names its tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TierChoice {
    /// The core chooses: the belljar tier when the sandbox has it and the world asks for nothing
    /// it lacks, otherwise the microVM.
    #[default]
    Auto,
    /// This tier, or a refusal before anything is copied or started.
    Only(Tier),
}

/// The ports of the belljar tier a sandbox may also run on: its machine, the cloner of the
/// caller's folder (a copy of its own, since the tier mounts no layer), and the build its guests
/// report to the start checks.
pub struct BelljarPorts<'a> {
    /// The tier's machine.
    pub machine: &'a dyn Machine,
    /// The cloner of the caller's folder: one whose workspace has no layer.
    pub cloner: &'a dyn Cloner,
    /// The build the start checks accept from its guests.
    pub expected_build: String,
}

/// The first thing the request asks for that the belljar tier cannot give, if any: a host the
/// rules allow (and so the relay, and any secret), a host port or socket, a terminal, or a layer
/// under an overlay (`kept`, opening on a kept copy; or the request's `layer`). The
/// guest's memory and processors are not among them: they size a microVM, and the belljar tier
/// sets no ceiling of either.
pub fn belljar_lacks(request: &Request, kept: bool) -> Option<TierFeature> {
    if !request.rules.hosts().is_empty() {
        Some(TierFeature::Network)
    } else if !request.ports.is_empty() || !request.sockets.is_empty() {
        Some(TierFeature::HostPorts)
    } else if request.terminal {
        Some(TierFeature::Terminal)
    } else if kept || request.layer {
        Some(TierFeature::Overlay)
    } else {
        None
    }
}

/// The tier a session of `request` runs on, when the sandbox has the belljar tier or not
/// (`belljar`). A request that names the belljar tier is refused with `tier_unsupported` when the
/// world asks for what it lacks, and with `sandbox_unavailable` when the sandbox does not have it.
pub fn choose_tier(request: &Request, kept: bool, belljar: bool) -> Result<Tier, Error> {
    let lacks = belljar_lacks(request, kept);
    match request.tier {
        TierChoice::Only(Tier::MicroVm) => Ok(Tier::MicroVm),
        TierChoice::Only(Tier::Belljar) => match (lacks, belljar) {
            (Some(feature), _) => Err(Error::TierUnsupported {
                tier: Tier::Belljar.name(),
                feature,
            }),
            (None, false) => Err(Error::SandboxUnavailable {
                missing: "the belljar tier".to_string(),
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            }),
            (None, true) => Ok(Tier::Belljar),
        },
        TierChoice::Auto if belljar && lacks.is_none() => Ok(Tier::Belljar),
        TierChoice::Auto => Ok(Tier::MicroVm),
    }
}

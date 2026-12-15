//! Which tier a sandbox session runs on (ADR kk9u): the belljar tier when the sandbox has it,
//! otherwise the microVM. The rule is here, so every caller gets the same answer.

use crate::{Error, Machine, Request};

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
    /// The core chooses: the belljar tier when the sandbox has it, otherwise the microVM.
    #[default]
    Auto,
    /// This tier, or a refusal before anything is copied or started.
    Only(Tier),
}

/// The ports of the belljar tier a sandbox may also run on: its machine, and the build its guests
/// report to the start checks. Its sessions use the sandbox's cloner, as the microVM's do: the
/// tier shows a layer's overlay as the microVM's guest mounts it.
pub struct BelljarPorts<'a> {
    /// The tier's machine.
    pub machine: &'a dyn Machine,
    /// The build the start checks accept from its guests.
    pub expected_build: String,
}

/// The tier a session of `request` runs on, when the sandbox has the belljar tier or not
/// (`belljar`): the tier the request names, else the belljar tier when the sandbox has it. A
/// request that names the belljar tier is refused with `sandbox_unavailable` when the sandbox does
/// not have it. What the belljar tier cannot answer once a command runs, a system call or a clone,
/// is `tier_unsupported` then, with the feature.
pub fn choose_tier(request: &Request, belljar: bool) -> Result<Tier, Error> {
    match request.tier {
        TierChoice::Only(Tier::MicroVm) => Ok(Tier::MicroVm),
        TierChoice::Only(Tier::Belljar) if !belljar => Err(Error::SandboxUnavailable {
            missing: "the belljar tier".to_string(),
            source: std::io::Error::from(std::io::ErrorKind::NotFound),
        }),
        TierChoice::Only(Tier::Belljar) => Ok(Tier::Belljar),
        TierChoice::Auto if belljar => Ok(Tier::Belljar),
        TierChoice::Auto => Ok(Tier::MicroVm),
    }
}

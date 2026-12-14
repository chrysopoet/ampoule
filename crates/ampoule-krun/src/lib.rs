//! The machine adapter of ampoule on libkrun: [`KrunMachine`] boots a microVM
//! and returns a [`Guest`](ampoule_sandbox::Guest) that drives the agent in it over vsock.
//!
//! libkrun's `krun_start_enter` takes over the process that calls it, so the VM runs in a **runner**,
//! the binary `ampoule-krun-runner` of this crate, which the caller's [`Program`](sequester::Program)
//! starts as a service. The service is the guest's process group: stopping it ends the VM, and its
//! memory is the VM's memory. The runner loads libkrun when it starts, so this crate builds without
//! it and a machine that has none says so ([`Error::SandboxUnavailable`]).
//!
//! The adapter decides nothing about access: it gives the guest the folders of the [`World`] and no
//! network device, and the start checks of `ampoule-sandbox` judge what came up.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

pub mod runner;
#[cfg(unix)]
pub mod sys;

/// The tier's name, as `tier_unsupported` carries it.
pub const TIER: &str = "microvm";

#[cfg(unix)]
mod machine;

#[cfg(unix)]
pub use machine::KrunMachine;

#[cfg(not(unix))]
mod unsupported;
#[cfg(not(unix))]
pub use unsupported::KrunMachine;

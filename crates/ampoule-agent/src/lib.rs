//! The agent in an ampoule guest (ADR 0003): the logic that answers the host's requests. [`serve`]
//! reads [`Request`](ampoule_wire::Request)s from a connection and answers each: it says it is there,
//! reports what the guest looks like, or runs a command and streams its output. The binary of this
//! crate listens on vsock and calls [`serve`] for each connection; the logic knows no vsock, so the
//! tests drive it over a pair of sockets.
//!
//! A command is started directly, in a process group of its own. When it ends, the group is killed
//! and reaped, so what it left running does not outlive it. The agent decides nothing about access:
//! the guest has only what the host gave it.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

#[cfg(unix)]
mod check;
#[cfg(unix)]
pub mod forward;
pub mod init;
pub mod memory;
#[cfg(unix)]
mod run;
#[cfg(unix)]
mod serve;
#[cfg(unix)]
pub mod sys;

#[cfg(unix)]
pub use check::{interfaces_from, mounts_from};
#[cfg(unix)]
pub use serve::{serve, BUILD};

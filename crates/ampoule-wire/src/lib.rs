//! The messages between the host and the agent in a guest, and their encoding (ADR 0005). The host
//! sends a [`Request`]; the agent answers with [`Response`]s. Both travel as frames over the vsock
//! connection: a length (4 bytes, big-endian, at most [`MAX_FRAME`]) and then that many bytes.
//!
//! The host reads what a guest sends, and a guest is not trusted, so every decoder here is strict and
//! bounded: it checks a length before it allocates, accepts no byte it does not know, and never
//! panics. This crate depends on nothing, so the agent in the guest stays small.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod codec;
mod message;

pub use codec::{
    read_request, read_response, write_request, write_response, WireError, MAX_FRAME, MAX_ITEMS,
};
/// The vsock port the agent listens on, in the guest. The host connects to it.
pub const PORT: u32 = 5000;

/// The vsock port the guest's relay connection goes to, on the host. The host's relay listens for it.
pub const RELAY_PORT: u32 = 6000;

/// The loopback port in the guest where the agent accepts a proxied HTTP request, and forwards it to
/// the relay. Commands in the guest are given it as their `HTTP_PROXY`.
pub const PROXY_PORT: u16 = 8080;

/// The vsock ports of the host ports a guest may reach (ADR 0034): a guest's connection to vsock port
/// `HOST_PORT_BASE + PORT` is carried to `PORT` on the host's loopback. Above every 16-bit port, so it
/// never meets [`PORT`] or [`RELAY_PORT`].
pub const HOST_PORT_BASE: u32 = 65536;

pub use message::{Checks, Exit, Mount, Refusal, Request, Response, RunRequest, Stream};

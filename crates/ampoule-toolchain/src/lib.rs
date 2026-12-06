//! Toolchain packs of the ampoule sandbox (ADR 0022, ADR 0030): official toolchains, fetched by the
//! host from a catalog, checked by the digest of each download and of the assembled tree, and
//! mounted read-only in the guest at `/toolchains/<tool>`.
//!
//! The [`Catalog`] lists the packs; a policy names one as a [`ToolchainRef`] (`TOOL@VERSION`); the
//! [`Store`] fetches it through the [`Download`] port the first time, and checks it every time. No
//! script of a download is run: a part's [`Layout`] says where its files go.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod catalog;
mod error;
mod lock;
mod reference;
mod resolve;
mod scripts;
mod store;
mod unpack;

use std::io;
use std::path::Path;

pub use catalog::{Catalog, Layout, Pack, Part, Script};
pub use error::ToolchainError;
pub use lock::{add_to_lock, read_lock};
pub use reference::{ToolchainRef, REFERENCE_PATTERN};
pub use resolve::{lock_path, resolve};
pub use store::{fetch_into, PackCheck, PackImage, Progress, Store};

/// The port that fetches a file. An adapter writes the body of `url` to the file `to`, which it
/// creates; it decides nothing about what it fetched, which the store checks.
pub trait Download {
    /// Fetches `url` into `to`. An error says why, for people; the caller reports it as
    /// [`ToolchainError::FetchFailed`].
    fn fetch(&self, url: &str, to: &Path) -> io::Result<()>;
}

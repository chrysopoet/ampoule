//! The port of the guest image: what a run asks of the folder it boots (ADR pmz3).

use std::path::Path;

use crate::Error;

/// Reads the identity of a guest image folder. A run compares it with the digest its request names
/// and boots nothing when they differ.
pub trait Images {
    /// The digest of the image folder `image`, as 64 lowercase hex digits. Fails with
    /// [`Error::SandboxUnavailable`] when the folder cannot be read.
    fn digest(&self, image: &Path) -> Result<String, Error>;
}

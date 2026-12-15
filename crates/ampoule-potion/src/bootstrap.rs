//! The root an install world runs in on a machine that keeps no userland pack yet: potion's
//! bootstrap image, the userland's pinned packages unpacked on the host as a carboy image (potion's
//! ADR n5rb). It holds every command potion's plans run, so the userland's own first install runs
//! in it, and so does any other pack's install made before the userland is kept.

use std::path::{Path, PathBuf};

pub use potion_apk::bootstrap::{BootstrapError, Fetch, FetchFailed};

/// The bootstrap root written by [`write_bootstrap`]: its image and the SHA-256 of the image file,
/// as a [`crate::ReadyPack`] gives them for a kept pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapRoot {
    /// The carboy image on the host.
    pub image: PathBuf,
    /// The SHA-256 of the image file, in lowercase hex.
    pub image_digest: String,
}

/// Writes the bootstrap root of the userland this build pins ([`crate::USERLAND_VERSION`]) for
/// `arch` at `image`, fetching each package through `fetch`. Each package is checked against its
/// pin before it is read; a failure leaves no image. Its errors are potion's, with their codes.
pub fn write_bootstrap(
    arch: &str,
    fetch: &dyn Fetch,
    image: &Path,
) -> Result<BootstrapRoot, BootstrapError> {
    potion_apk::bootstrap::write_image(potion_apk::PACKAGES, arch, fetch, image)?;
    let image_digest = crate::store::sha256_of(image).map_err(|e| {
        let _ = std::fs::remove_file(image);
        BootstrapError::Io {
            detail: e.to_string(),
        }
    })?;
    Ok(BootstrapRoot {
        image: image.to_path_buf(),
        image_digest,
    })
}

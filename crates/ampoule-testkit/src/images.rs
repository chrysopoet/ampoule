//! A fake image store: it answers the digest it is given, or fails.

use std::io;
use std::path::Path;

use ampoule_sandbox::{Error, Images};

/// An [`Images`] that answers one digest for every folder, or, with `None`, fails as an unreadable
/// image does, with [`Error::SandboxUnavailable`].
#[derive(Debug, Clone, Default)]
pub struct FakeImages {
    /// The digest every folder has, or `None` to fail.
    pub digest: Option<String>,
}

impl FakeImages {
    /// Images that all have `digest`.
    pub fn answering(digest: impl Into<String>) -> FakeImages {
        FakeImages {
            digest: Some(digest.into()),
        }
    }
}

impl Images for FakeImages {
    fn digest(&self, image: &Path) -> Result<String, Error> {
        self.digest
            .clone()
            .ok_or_else(|| Error::SandboxUnavailable {
                missing: format!("a readable guest image at {}", image.display()),
                source: io::Error::other("the fake cannot read images"),
            })
    }
}

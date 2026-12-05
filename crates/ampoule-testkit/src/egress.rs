//! A fake egress: relays that carry no traffic, and that can refuse to listen on demand.

use std::io;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Decision, Egress, EgressRules, Error, Relay};

/// An [`Egress`] whose relays take no requests, and which can fail to open.
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeEgress {
    /// The relay cannot listen: every open fails with [`Error::EgressFailed`].
    pub cannot_listen: bool,
}

impl Egress for FakeEgress {
    fn open(&self, _rules: &EgressRules) -> Result<Box<dyn Relay>, Error> {
        if self.cannot_listen {
            return Err(Error::EgressFailed(io::Error::other("cannot listen")));
        }
        Ok(Box::new(FakeRelay {
            address: std::env::temp_dir().join("ampoule-fake-relay.sock"),
        }))
    }
}

/// A relay of [`FakeEgress`]. It has no socket and records no decisions.
pub struct FakeRelay {
    address: PathBuf,
}

impl Relay for FakeRelay {
    fn address(&self) -> &Path {
        &self.address
    }

    fn decisions(&self) -> Vec<Decision> {
        Vec::new()
    }

    fn close(self: Box<Self>) -> Result<Vec<Decision>, Error> {
        Ok(Vec::new())
    }
}

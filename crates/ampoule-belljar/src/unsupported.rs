//! Where the library has no Unix socket to reach a runner (Windows), a request for a guest is
//! refused. belljar itself runs only on macOS on Apple silicon (ADR nbn5).

use std::path::PathBuf;

use ampoule_sandbox::{Error, Guest, Machine, World};
use sequester::Program;

/// A machine that refuses every boot: this system has no belljar platform.
pub struct BelljarMachine;

impl BelljarMachine {
    /// Takes the same arguments as the machine of other systems, and ignores them.
    pub fn new(_program: Box<dyn Program>, _runner: impl Into<PathBuf>) -> BelljarMachine {
        BelljarMachine
    }
}

impl Machine for BelljarMachine {
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
        if let Some(feature) = crate::unsupported(world) {
            return Err(crate::refused(feature));
        }
        Err(Error::SandboxUnsupported {
            reason: "belljar runs on macOS on Apple silicon",
        })
    }
}

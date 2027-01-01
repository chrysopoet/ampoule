//! Where the library has no Unix socket to reach a runner (Windows), a request for a guest is
//! refused. belljar itself runs only on macOS on Apple silicon (ADR nbn5).

use std::path::PathBuf;

use poet_proc::Program;
use poet_sandbox::{Error, Guest, Machine, World};

use crate::protocol::ReadAheadRange;

/// A machine that refuses every boot: this system has no belljar platform.
pub struct BelljarMachine;

impl BelljarMachine {
    /// Takes the same arguments as the machine of other systems, and ignores them.
    pub fn new(_program: Box<dyn Program>, _runner: impl Into<PathBuf>) -> BelljarMachine {
        BelljarMachine
    }

    /// Takes optional cold read-ahead ranges and ignores them on unsupported platforms.
    pub fn with_read_ahead(self, _ranges: Vec<ReadAheadRange>) -> BelljarMachine {
        self
    }
}

impl Machine for BelljarMachine {
    fn boot(&self, _world: &World) -> Result<Box<dyn Guest>, Error> {
        Err(Error::SandboxUnsupported {
            reason: "belljar runs on macOS on Apple silicon",
        })
    }
}

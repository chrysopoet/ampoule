//! Where the library has no Unix socket to reach a runner (Windows), a request for a guest is
//! refused. `poet-vm` itself runs only on macOS on Apple silicon (ADR nbn5).

use std::path::PathBuf;

use poet_proc::Program;
use poet_sandbox::{Error, Guest, Machine, World};

use crate::protocol::ReadAheadRange;

/// A machine that refuses every boot: this system has no `poet-vm` platform.
pub struct PoetVmMachine;

impl PoetVmMachine {
    /// Takes the same arguments as the machine of other systems, and ignores them.
    pub fn new(_program: Box<dyn Program>, _runner: impl Into<PathBuf>) -> PoetVmMachine {
        PoetVmMachine
    }

    /// Takes optional cold read-ahead ranges and ignores them on unsupported platforms.
    pub fn with_read_ahead(self, _ranges: Vec<ReadAheadRange>) -> PoetVmMachine {
        self
    }
}

impl Machine for PoetVmMachine {
    fn boot(&self, _world: &World) -> Result<Box<dyn Guest>, Error> {
        Err(Error::SandboxUnsupported {
            reason: "poet-vm runs on macOS on Apple silicon",
        })
    }
}

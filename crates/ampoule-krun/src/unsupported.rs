//! Where libkrun has no released backend (Windows, ADR cz6e), a request for a guest is refused.

use std::path::PathBuf;

use ampoule_sandbox::{Error, Guest, Machine, World};
use sequester::Program;

/// A machine that refuses every boot: this system has no released libkrun backend.
pub struct KrunMachine;

impl KrunMachine {
    /// Takes the same arguments as the machine of other systems, and ignores them.
    pub fn new(_program: Box<dyn Program>, _runner: impl Into<PathBuf>) -> KrunMachine {
        KrunMachine
    }
}

impl Machine for KrunMachine {
    fn boot(&self, _world: &World) -> Result<Box<dyn Guest>, Error> {
        Err(Error::SandboxUnsupported {
            reason: "libkrun has no released backend for this system",
        })
    }
}

//! The core of ampoule: the supervisor's types and ports (ADR 0001). A [`Start`] says what to run;
//! the [`Program`] port runs it, as a command that runs to its end ([`Program::execute`]) or as a
//! service that keeps running ([`Program::start`]); [`wait_ready`] waits until a service answers a
//! [`Probe`] the caller gives. The adapter that starts real processes is `ampoule-process`; tests use
//! the fake of `ampoule-testkit`.
//!
//! This crate depends on nothing, and knows no system.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod error;
mod ready;
mod start;

pub use error::{Error, NotStarted};
pub use ready::{wait_ready, Probe, Readiness};
pub use start::{Start, Stderr, Stdout, DEFAULT_GRACE, TAIL_BYTES};

use std::time::Duration;

/// What a command that ran to its end produced (or was stopped at its time limit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    /// What the command wrote on standard output, when the start keeps it ([`Stdout::Keep`]).
    /// Empty when it was stopped at its time limit, and when the output went to the caller's.
    pub stdout: Vec<u8>,
    /// The last [`TAIL_BYTES`] at most of what the command wrote on standard error, when the start
    /// keeps it ([`Stderr::Tail`]). Empty otherwise.
    pub stderr_tail: Vec<u8>,
    /// The exit code, or `None` when a signal or the time limit ended it.
    pub code: Option<i32>,
    /// The time from starting the command until it ended.
    pub elapsed: Duration,
    /// Whether the time limit was reached and the command was stopped.
    pub timed_out: bool,
    /// The largest resident memory of the command's own process, in bytes.
    pub peak_memory: u64,
}

/// Whether a started service is still running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    /// The service is running.
    Running,
    /// It has ended, with this exit code (`None` when a signal ended it).
    Exited(Option<i32>),
}

/// The memory of a running service's own process, now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// Its resident memory now, in bytes.
    pub resident: u64,
    /// On macOS, its physical footprint now, in bytes, which counts the GPU memory it holds. `None`
    /// on every other system: a figure a system cannot give is absent, never zero.
    pub footprint: Option<u64>,
}

/// What a stopped service used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped {
    /// The largest resident memory of the service's own process, from its start until it ended, in
    /// bytes. A process the service started is not counted.
    pub peak_memory: u64,
    /// On macOS, the kernel's lifetime peak of the physical footprint of the service's own process,
    /// in bytes, as `/usr/bin/time -l` reports it. It counts the GPU memory the process held, which
    /// resident memory does not. `None` on every other system.
    pub peak_footprint: Option<u64>,
}

/// A service that was started. Dropping it stops the service and everything it started, so no code
/// path can forget to stop it.
pub trait Service {
    /// Whether the service is still running, and with what code it ended if it is not.
    fn state(&mut self) -> Result<ServiceState, Error>;

    /// The memory of the service's own process now, or `None` when it has ended.
    fn memory(&mut self) -> Result<Option<Reading>, Error>;

    /// The last [`TAIL_BYTES`] at most of what the service wrote on standard error, when its start
    /// keeps it ([`Stderr::Tail`]). Empty otherwise. It can be read at any time, after a stop too.
    fn tail(&mut self) -> Result<Vec<u8>, Error>;

    /// Stops the service and everything it started, waits until its process has ended, and returns
    /// what it used. A service that has already ended is not an error, and a second stop gives the
    /// same answer. An error means its memory could not be read; the service is stopped all the same.
    fn stop(&mut self) -> Result<Stopped, Error>;
}

/// The port for starting programs. Every program is started in its own process group (a job object
/// on Windows), and everything it starts ends with it.
pub trait Program {
    /// Runs a command to its end, waiting for at most `limit` (no limit when `None`). At the limit,
    /// the command and everything it started are stopped, and the execution says so. Whatever the
    /// command leaves running when it ends is stopped too.
    fn execute(&self, start: &Start, limit: Option<Duration>) -> Result<Execution, Error>;

    /// Starts a program that keeps running, and returns without waiting for it.
    fn start(&self, start: &Start) -> Result<Box<dyn Service>, Error>;
}

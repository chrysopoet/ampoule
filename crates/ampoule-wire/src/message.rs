//! The messages. Text that a system may give as bytes (arguments, paths) is bytes.

/// What the host asks the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Are you there? Answered with [`Response::Pong`].
    Ping,
    /// Report what the guest looks like, for the start checks. Answered with
    /// [`Response::Checked`].
    Check,
    /// Run a command. Answered with any number of [`Response::Output`], then one
    /// [`Response::Exited`], or with one [`Response::Refused`] when it could not be started. While it
    /// runs the host sends nothing more on the connection, and closing the connection stops it.
    Run(RunRequest),
    /// Run a command on a terminal of this size (ADR 0033). Answered as a [`Request::Run`], with the
    /// terminal's bytes as standard output. Until the command ends, the host may send
    /// [`Request::Input`] and [`Request::Resize`] on the same connection.
    Terminal {
        /// The command.
        run: RunRequest,
        /// The terminal's rows.
        rows: u16,
        /// The terminal's columns.
        cols: u16,
    },
    /// Bytes typed into the terminal of the running command.
    Input(Vec<u8>),
    /// The terminal of the running command has a new size.
    Resize {
        /// Rows.
        rows: u16,
        /// Columns.
        cols: u16,
    },
}

/// A command to run in the guest: started directly, with no shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// The program and its arguments. It must not be empty.
    pub argv: Vec<Vec<u8>>,
    /// The folder to run in, or the agent's own when absent.
    pub dir: Option<Vec<u8>>,
    /// Variables to set, in order, on top of the agent's environment.
    pub env: Vec<(Vec<u8>, Vec<u8>)>,
}

/// What the agent answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    /// The answer to [`Request::Ping`].
    Pong,
    /// The answer to [`Request::Check`].
    Checked(Checks),
    /// A piece of a running command's output.
    Output {
        /// Which stream it came from.
        stream: Stream,
        /// The bytes, in the order the command wrote them on that stream.
        data: Vec<u8>,
    },
    /// The command ended. The last answer to a [`Request::Run`].
    Exited(Exit),
    /// The command was not started, and nothing ran.
    Refused(Refusal),
}

/// A stream of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// It exited with this code.
    Code(i32),
    /// This signal ended it.
    Signal(i32),
}

/// Why a command was not started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The request had no program.
    NoProgram,
    /// The program does not exist.
    NotFound,
    /// The program exists but may not be run.
    NotAllowed,
    /// Any other reason.
    Other,
}

/// What a guest looks like, as the agent reads it, for the start checks of ADR 0004.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checks {
    /// The identity of the agent's build.
    pub build: String,
    /// The network interfaces, without the loopback one. A guest has none.
    pub interfaces: Vec<String>,
    /// The mounts of the host's folders, which must equal the grants.
    pub mounts: Vec<Mount>,
}

/// A host folder mounted in the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// Where it is mounted in the guest.
    pub path: String,
    /// Whether the guest may not write to it.
    pub read_only: bool,
}

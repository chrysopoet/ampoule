//! The machine and its guests: each guest a runner process that answers on a Unix socket.

use std::io;
use std::net::Shutdown;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use ampoule_sandbox::{
    CommandWatch, Error, Guest, GuestCommand, GuestExit, GuestOutcome, GuestReport, Machine, Mount,
    Stream, TerminalEvent, TierFeature, Usage, World,
};
use ampoule_wire::{read_frame, write_request, Request, RunRequest, WireError};
use sequester::{Program, Service, ServiceState, Start, Stderr};
use tempfile::TempDir;

use crate::protocol::{
    protocol_of_runner, Answer, End, RunnerArgs, ANSWER_LIMIT, EXIT_NO_PLATFORM, EXIT_PROTOCOL,
    EXIT_USAGE, PROTOCOL,
};
use crate::{refused, unsupported};

/// How long a runner has to pack the world and answer after it starts. Packing takes time in
/// proportion to the bytes of the root and the grants.
const BOOT_TIMEOUT: Duration = Duration::from_secs(120);

/// How often the runner is asked while it starts.
const POLL: Duration = Duration::from_millis(5);

/// How long one answer to a ping may take while the runner starts.
const PING_WAIT: Duration = Duration::from_millis(500);

/// A [`Machine`] whose guests each run their commands in belljar's process VM, in a runner process.
pub struct BelljarMachine {
    program: Box<dyn Program>,
    runner: PathBuf,
    sockets: PathBuf,
    boot_timeout: Duration,
}

impl BelljarMachine {
    /// A machine that starts `runner` (the binary `ampoule-belljar-runner`, signed with the
    /// hypervisor entitlement on macOS) with `program`, which stops it when the guest ends.
    pub fn new(program: Box<dyn Program>, runner: impl Into<PathBuf>) -> BelljarMachine {
        BelljarMachine {
            program,
            runner: runner.into(),
            sockets: std::env::temp_dir(),
            boot_timeout: BOOT_TIMEOUT,
        }
    }

    /// Puts each guest's socket and scratch folder under `folder`. A socket path is short on every
    /// system (104 bytes on macOS), so keep it short.
    pub fn with_socket_folder(mut self, folder: impl Into<PathBuf>) -> BelljarMachine {
        self.sockets = folder.into();
        self
    }

    /// Changes how long a runner has to pack the world and answer.
    pub fn with_boot_timeout(mut self, timeout: Duration) -> BelljarMachine {
        self.boot_timeout = timeout;
        self
    }
}

impl Machine for BelljarMachine {
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
        if let Some(feature) = unsupported(world) {
            return Err(refused(feature));
        }
        let folder = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in(&self.sockets)
            .map_err(|source| Error::SandboxUnavailable {
                missing: format!("a folder for the guest in {}", self.sockets.display()),
                source,
            })?;
        let socket = folder.path().join("a.sock");
        let scratch = folder.path().join("s");
        std::fs::create_dir(&scratch).map_err(|source| Error::SandboxUnavailable {
            missing: format!("a scratch folder in {}", folder.path().display()),
            source,
        })?;
        let args = RunnerArgs::for_world(world, socket.clone(), scratch);
        let start = Start::new(&self.runner)
            .args(args.to_command_line())
            .stderr(Stderr::Tail);
        let mut service = self.program.start(&start).map_err(|error| match error {
            sequester::Error::NotStarted { source, .. } => Error::SandboxUnavailable {
                missing: format!("the runner {}", self.runner.display()),
                source,
            },
            other => Error::SandboxUnavailable {
                missing: "the runner".to_string(),
                source: io::Error::other(other.to_string()),
            },
        })?;
        wait_for_runner(&mut *service, &socket, self.boot_timeout)?;
        Ok(Box::new(BelljarGuest {
            service,
            socket,
            _folder: folder,
        }))
    }
}

/// Asks the runner until it answers, it ends, or the time is up.
fn wait_for_runner(
    service: &mut dyn Service,
    socket: &Path,
    timeout: Duration,
) -> Result<(), Error> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(ServiceState::Exited(code)) = service.state() {
            return Err(runner_ended(service, code));
        }
        if ping(socket) {
            return Ok(());
        }
        if Instant::now() > deadline {
            let _ = service.stop();
            return Err(Error::GuestLost(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the runner did not answer within {timeout:?}{}",
                    tail(service)
                ),
            )));
        }
        thread::sleep(POLL);
    }
}

fn ping(socket: &Path) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(PING_WAIT));
    write_request(&mut stream, &Request::Ping).is_ok()
        && matches!(read_answer(&mut stream), Ok(Some(Answer::Pong)))
}

/// Reads one answer of the runner; `None` when it ended the connection without one.
fn read_answer(stream: &mut UnixStream) -> Result<Option<Answer>, WireError> {
    match read_frame(stream, ANSWER_LIMIT)? {
        Some(frame) => Answer::decode(&frame)
            .map(Some)
            .map_err(|_| WireError::Malformed),
        None => Ok(None),
    }
}

/// The error for a runner that ended before it answered. The exit codes the runner documents are
/// cases of their own: no belljar platform, a command line it refused, another protocol.
fn runner_ended(service: &mut dyn Service, code: Option<i32>) -> Error {
    match code {
        Some(EXIT_NO_PLATFORM) => {
            return Error::SandboxUnsupported {
                reason: "belljar runs on macOS on Apple silicon",
            }
        }
        Some(EXIT_PROTOCOL) => {
            // A runner that exits so prints its number alone; anything else is not a stated cause.
            let said = service.tail().unwrap_or_default();
            if let Some(found) = protocol_of_runner(&said) {
                return Error::RunnerMismatch {
                    sent: PROTOCOL,
                    found,
                };
            }
        }
        Some(code @ EXIT_USAGE) => {
            return Error::RunnerRefused {
                code,
                output: tail(service),
            }
        }
        _ => {}
    }
    let ended = match code {
        Some(code) => format!("exit {code}"),
        None => "a signal".to_string(),
    };
    Error::GuestLost(io::Error::other(format!(
        "the runner ended with {ended} before it answered{}",
        tail(service)
    )))
}

/// The last words of the runner, for an error's detail.
fn tail(service: &mut dyn Service) -> String {
    match service.tail() {
        Ok(bytes) if !bytes.is_empty() => format!(": {}", String::from_utf8_lossy(&bytes).trim()),
        _ => String::new(),
    }
}

/// A guest whose runner is running.
struct BelljarGuest {
    service: Box<dyn Service>,
    socket: PathBuf,
    _folder: TempDir,
}

impl BelljarGuest {
    fn connect(&mut self) -> Result<UnixStream, Error> {
        UnixStream::connect(&self.socket).map_err(|source| self.lost(source))
    }

    /// The error for a guest that stopped answering, with what the runner last said.
    fn lost(&mut self, source: impl std::fmt::Display) -> Error {
        Error::GuestLost(io::Error::other(format!(
            "{source}{}",
            tail(&mut *self.service)
        )))
    }

    fn ask(&mut self, request: &Request) -> Result<UnixStream, Error> {
        let mut stream = self.connect()?;
        write_request(&mut stream, request).map_err(|e| self.lost(e))?;
        Ok(stream)
    }
}

/// The wire's form of a command.
fn run_request(command: &GuestCommand) -> RunRequest {
    let bytes = |s: &std::ffi::OsString| s.clone().into_vec();
    RunRequest {
        argv: command.argv.iter().map(bytes).collect(),
        dir: command.dir.as_ref().map(|d| d.as_bytes().to_vec()),
        env: command
            .env
            .iter()
            .map(|(k, v)| (bytes(k), bytes(v)))
            .collect(),
    }
}

impl Guest for BelljarGuest {
    fn check(&mut self) -> Result<GuestReport, Error> {
        let mut stream = self.ask(&Request::Check)?;
        match read_answer(&mut stream) {
            Ok(Some(Answer::Checked { build, mounts })) => Ok(GuestReport {
                build,
                // belljar gives a world no network device at all.
                interfaces: vec![],
                mounts: mounts
                    .into_iter()
                    .map(|(path, read_only)| Mount { path, read_only })
                    .collect(),
            }),
            Ok(other) => Err(self.lost(format!("the runner answered a check with {other:?}"))),
            Err(error) => Err(self.lost(error)),
        }
    }

    fn exec(&mut self, command: &GuestCommand) -> Result<GuestOutcome, Error> {
        let mut stream = self.ask(&Request::Run(run_request(command)))?;
        // The watch ends the connection when the command's limit or interruption passes, and the
        // runner then cancels the run.
        let connection = stream.try_clone().map_err(|e| self.lost(e))?;
        let watch = CommandWatch::start(command, move || {
            let _ = connection.shutdown(Shutdown::Both);
        });
        let answer = read_answer(&mut stream);
        let fired = watch.finish();
        let (end, stdout, stderr, truncated) = match (answer, fired) {
            // The run's own answer came first, so it is the outcome.
            (
                Ok(Some(Answer::Ran {
                    end,
                    stdout,
                    stderr,
                    truncated,
                })),
                _,
            ) => (end, stdout, stderr, truncated),
            (_, Some(stopped)) => {
                return Ok(GuestOutcome {
                    exit: stopped,
                    stdout: vec![],
                    stderr: vec![],
                    truncated: false,
                })
            }
            (Ok(None), None) => return Err(self.lost("the runner ended before the command did")),
            (Ok(Some(other)), None) => {
                return Err(self.lost(format!("the runner answered a run with {other:?}")))
            }
            (Err(error), None) => return Err(self.lost(error)),
        };
        let exit = match end {
            End::Code(code) => GuestExit::Code(code),
            End::NotStarted(reason) => GuestExit::NotStarted(reason),
            End::UnknownCall(nr) => return Err(refused(TierFeature::SystemCall(nr))),
            End::NoShell => return Err(refused(TierFeature::Shell)),
            End::Failed(detail) => return Err(self.lost(format!("the run failed: {detail}"))),
        };
        // belljar gives the output when the run ends, so the sink gets it then, standard output
        // first.
        if let Some(sink) = &command.output {
            if !stdout.is_empty() {
                sink.write(Stream::Stdout, &stdout);
            }
            if !stderr.is_empty() {
                sink.write(Stream::Stderr, &stderr);
            }
        }
        Ok(GuestOutcome {
            exit,
            stdout,
            stderr,
            truncated,
        })
    }

    fn terminal(
        &mut self,
        _command: &GuestCommand,
        _rows: u16,
        _cols: u16,
        _events: std::sync::mpsc::Receiver<TerminalEvent>,
    ) -> Result<GuestOutcome, Error> {
        Err(refused(TierFeature::Terminal))
    }

    fn stop(mut self: Box<Self>) -> Result<Usage, Error> {
        self.service
            .stop()
            .map(Usage::from)
            .map_err(|error| Error::GuestLost(io::Error::other(error.to_string())))
    }
}

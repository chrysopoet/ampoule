//! The machine and its guests on a system that has libkrun.

use std::ffi::OsString;
use std::io;
use std::net::Shutdown;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ampoule_sandbox::{
    Error, Guest, GuestCommand, GuestExit, GuestOutcome, GuestReport, Machine, Mount, OutputSink,
    Usage, World, OUTPUT_LIMIT,
};
use ampoule_wire::{
    read_response, write_request, Exit, Refusal, Request, Response, RunRequest, Stream, WireError,
};
use sequester::{NotStarted, Program, Service, ServiceState, Start, Stderr};
use tempfile::TempDir;

use crate::runner::{
    protocol_of_runner, RunnerArgs, EXIT_NO_LIBKRUN, EXIT_PROTOCOL, EXIT_USAGE, PROTOCOL,
};

/// How long a guest has to answer its agent after the runner starts.
const BOOT_TIMEOUT: Duration = Duration::from_secs(20);

/// How often the agent is asked while a guest boots.
const POLL: Duration = Duration::from_millis(5);

/// How long one answer of the agent may take while a guest boots. The agent answers a ping at once.
const PING_WAIT: Duration = Duration::from_millis(500);

/// A [`Machine`] that boots each guest as a libkrun microVM in a runner process.
pub struct KrunMachine {
    program: Box<dyn Program>,
    runner: PathBuf,
    sockets: PathBuf,
    boot_timeout: Duration,
}

impl KrunMachine {
    /// A machine that starts `runner` (the binary `ampoule-krun-runner`, signed with the hypervisor
    /// entitlement on macOS) with `program`, which stops it when the guest ends.
    pub fn new(program: Box<dyn Program>, runner: impl Into<PathBuf>) -> KrunMachine {
        KrunMachine {
            program,
            runner: runner.into(),
            sockets: std::env::temp_dir(),
            boot_timeout: BOOT_TIMEOUT,
        }
    }

    /// Puts the Unix sockets of the guests under `folder`. A socket path is short on every system
    /// (104 bytes on macOS), so keep it short.
    pub fn with_socket_folder(mut self, folder: impl Into<PathBuf>) -> KrunMachine {
        self.sockets = folder.into();
        self
    }

    /// Changes how long a guest has to answer its agent.
    pub fn with_boot_timeout(mut self, timeout: Duration) -> KrunMachine {
        self.boot_timeout = timeout;
        self
    }
}

impl Machine for KrunMachine {
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
        if let Some(trust) = &world.trust {
            trust_in(&world.image, trust).map_err(Error::WorkspaceFailed)?;
        }
        let folder = tempfile::Builder::new()
            .prefix("ak")
            .tempdir_in(&self.sockets)
            .map_err(|source| Error::SandboxUnavailable {
                missing: format!("a folder for sockets in {}", self.sockets.display()),
                source,
            })?;
        let socket = folder.path().join("a.sock");
        let args = RunnerArgs::for_world(world, &socket);
        let start = with_library_path(
            Start::new(&self.runner)
                .args(args.to_command_line())
                .stderr(Stderr::Tail),
        );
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
        wait_for_agent(&mut *service, &socket, self.boot_timeout)?;
        Ok(Box::new(KrunGuest {
            service,
            socket,
            _folder: folder,
        }))
    }
}

/// libkrun loads libkrunfw by its bare name, and macOS looks for that only in `/usr/local/lib` and
/// `/usr/lib` unless told. Homebrew installs it in `/opt/homebrew/lib`, so the runner is told to look
/// there too. Where the libraries are found is decided with the distribution (ADR 0002).
#[cfg(target_os = "macos")]
fn with_library_path(start: Start) -> Start {
    start.env(
        "DYLD_FALLBACK_LIBRARY_PATH",
        "/opt/homebrew/lib:/usr/local/lib:/usr/lib",
    )
}

#[cfg(not(target_os = "macos"))]
fn with_library_path(start: Start) -> Start {
    start
}

/// Asks the agent until it answers, the runner ends, or the time is up.
fn wait_for_agent(
    service: &mut dyn Service,
    socket: &std::path::Path,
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
                    "the agent did not answer within {timeout:?}{}",
                    tail(service)
                ),
            )));
        }
        thread::sleep(POLL);
    }
}

fn ping(socket: &std::path::Path) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(PING_WAIT));
    write_request(&mut stream, &Request::Ping).is_ok()
        && matches!(read_response(&mut stream), Ok(Some(Response::Pong)))
}

/// The error for a runner that ended before the agent answered. The exit codes the runner documents
/// are cases of their own (ADR 0057): no libkrun, a command line it refused, another protocol.
fn runner_ended(service: &mut dyn Service, code: Option<i32>) -> Error {
    match code {
        Some(EXIT_NO_LIBKRUN) => {
            return Error::SandboxUnavailable {
                missing: "libkrun".to_string(),
                source: io::Error::other(tail(service)),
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
        "the runner ended with {ended} before the agent answered{}",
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

/// A guest that is running in a runner process.
struct KrunGuest {
    service: Box<dyn Service>,
    socket: PathBuf,
    _folder: TempDir,
}

impl KrunGuest {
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

    fn broken(&mut self, error: WireError) -> Error {
        self.lost(error)
    }

    /// Reads a command's answer on `stream`, with its output into the outcome and the command's sink,
    /// while its time limit and interruption are watched.
    fn answer(
        &mut self,
        stream: &mut UnixStream,
        command: &GuestCommand,
    ) -> Result<GuestOutcome, Error> {
        let watch = Watch::start(stream, command.timeout, command.interrupted.clone())
            .map_err(|e| self.lost(e))?;
        let (mut stdout, mut stderr, mut truncated) = (vec![], vec![], false);
        let answer = read_answer(
            stream,
            command.output.as_ref(),
            &mut stdout,
            &mut stderr,
            &mut truncated,
        );
        let fired = watch.finish();
        let exit = match (answer, fired) {
            // The command's own answer came first, so it is the outcome.
            (Ok(Some(Answer::Exited(exit))), _) => match exit {
                Exit::Code(code) => GuestExit::Code(code),
                Exit::Signal(signal) => GuestExit::Signal(signal),
            },
            (Ok(Some(Answer::Refused(reason))), _) => GuestExit::NotStarted(match reason {
                Refusal::NotFound => NotStarted::NotFound,
                Refusal::NotAllowed => NotStarted::NotAllowed,
                Refusal::NoProgram | Refusal::Other => NotStarted::Other,
            }),
            // The watch ended the connection: the command was stopped by its limit or interruption.
            (_, Some(stopped)) => stopped,
            (Ok(None), None) => return Err(self.lost("the guest ended before the command did")),
            (Err(error), None) => return Err(self.broken(error)),
        };
        Ok(GuestOutcome {
            exit,
            stdout,
            stderr,
            truncated,
        })
    }
}

/// The wire's form of a command.
fn run_request(command: &GuestCommand) -> RunRequest {
    let bytes = |s: &OsString| s.clone().into_vec();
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

impl Guest for KrunGuest {
    fn check(&mut self) -> Result<GuestReport, Error> {
        let mut stream = self.connect()?;
        write_request(&mut stream, &Request::Check).map_err(|e| self.broken(e))?;
        match read_response(&mut stream).map_err(|e| self.broken(e))? {
            Some(Response::Checked(checks)) => Ok(GuestReport {
                build: checks.build,
                interfaces: checks.interfaces,
                mounts: checks
                    .mounts
                    .into_iter()
                    .map(|m| Mount {
                        path: m.path,
                        read_only: m.read_only,
                    })
                    .collect(),
            }),
            other => Err(self.lost(format!("the agent answered a check with {other:?}"))),
        }
    }

    fn exec(&mut self, command: &GuestCommand) -> Result<GuestOutcome, Error> {
        let mut stream = self.connect()?;
        write_request(&mut stream, &Request::Run(run_request(command)))
            .map_err(|e| self.broken(e))?;
        self.answer(&mut stream, command)
    }

    fn terminal(
        &mut self,
        command: &GuestCommand,
        rows: u16,
        cols: u16,
        events: std::sync::mpsc::Receiver<ampoule_sandbox::TerminalEvent>,
    ) -> Result<GuestOutcome, Error> {
        use ampoule_sandbox::TerminalEvent;
        let mut stream = self.connect()?;
        let request = Request::Terminal {
            run: run_request(command),
            rows,
            cols,
        };
        write_request(&mut stream, &request).map_err(|e| self.broken(e))?;
        // The caller's keys and sizes go to the agent on the same connection, until the command
        // ends (ADR 0029).
        let mut forward = stream.try_clone().map_err(|e| self.lost(e))?;
        let done = Arc::new(AtomicBool::new(false));
        let stop = done.clone();
        let forwarder = thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let request = match events.recv_timeout(WATCH_POLL) {
                    Ok(TerminalEvent::Input(data)) => Request::Input(data),
                    Ok(TerminalEvent::Resize { rows, cols }) => Request::Resize { rows, cols },
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                };
                if write_request(&mut forward, &request).is_err() {
                    return;
                }
            }
        });
        let outcome = self.answer(&mut stream, command);
        done.store(true, Ordering::SeqCst);
        // Closing the connection ends the agent's reader of keys.
        let _ = stream.shutdown(Shutdown::Both);
        let _ = forwarder.join();
        outcome
    }

    fn stop(mut self: Box<Self>) -> Result<Usage, Error> {
        self.service
            .stop()
            .map(Usage::from)
            .map_err(|error| Error::GuestLost(io::Error::other(error.to_string())))
    }
}

/// The last answer of a command: its exit, or the refusal to start it.
enum Answer {
    Exited(Exit),
    Refused(Refusal),
}

/// Reads the output of a command into the buffers, up to [`OUTPUT_LIMIT`] per stream, until its
/// answer, and gives each piece to the sink as it comes (ADR 0021). `None` when the connection ended
/// cleanly before an answer.
fn read_answer(
    stream: &mut UnixStream,
    sink: Option<&OutputSink>,
    stdout: &mut Vec<u8>,
    stderr: &mut Vec<u8>,
    truncated: &mut bool,
) -> Result<Option<Answer>, WireError> {
    loop {
        match read_response(stream)? {
            Some(Response::Output { stream, data }) => {
                if let Some(sink) = sink {
                    let which = match stream {
                        Stream::Stdout => ampoule_sandbox::Stream::Stdout,
                        Stream::Stderr => ampoule_sandbox::Stream::Stderr,
                    };
                    sink.write(which, &data);
                }
                let into = if stream == Stream::Stdout {
                    &mut *stdout
                } else {
                    &mut *stderr
                };
                let room = OUTPUT_LIMIT - into.len();
                *truncated |= data.len() > room;
                into.extend_from_slice(&data[..data.len().min(room)]);
            }
            Some(Response::Exited(exit)) => return Ok(Some(Answer::Exited(exit))),
            Some(Response::Refused(reason)) => return Ok(Some(Answer::Refused(reason))),
            Some(_) => return Err(WireError::Malformed),
            None => return Ok(None),
        }
    }
}

/// How often the watch looks at the clock and at the interruption flag.
const WATCH_POLL: Duration = Duration::from_millis(10);

/// Ends a command's connection when its time limit passes or its caller is interrupted. The guest
/// itself is stopped by its caller when the run ends; this only stops the wait for the answer.
struct Watch {
    done: Arc<AtomicBool>,
    fired: Arc<Mutex<Option<GuestExit>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Watch {
    fn start(
        stream: &UnixStream,
        timeout: Option<Duration>,
        interrupted: Option<Arc<AtomicBool>>,
    ) -> io::Result<Watch> {
        let connection = stream.try_clone()?;
        let done = Arc::new(AtomicBool::new(false));
        let fired: Arc<Mutex<Option<GuestExit>>> = Arc::new(Mutex::new(None));
        let deadline = timeout.map(|limit| Instant::now() + limit);
        let (flag_done, flag_fired) = (done.clone(), fired.clone());
        let handle = thread::spawn(move || {
            while !flag_done.load(Ordering::SeqCst) {
                let stopped = if interrupted
                    .as_ref()
                    .is_some_and(|f| f.load(Ordering::SeqCst))
                {
                    Some(GuestExit::Interrupted)
                } else if deadline.is_some_and(|at| Instant::now() >= at) {
                    Some(GuestExit::TimedOut)
                } else {
                    None
                };
                if let Some(stopped) = stopped {
                    *flag_fired.lock().unwrap_or_else(|p| p.into_inner()) = Some(stopped);
                    let _ = connection.shutdown(Shutdown::Both);
                    return;
                }
                // Woken at once by `finish`, so a command that ends costs no wait here.
                thread::park_timeout(WATCH_POLL);
            }
        });
        Ok(Watch {
            done,
            fired,
            handle: Some(handle),
        })
    }

    /// Ends the watch, and returns how it stopped the command, if it did.
    fn finish(mut self) -> Option<GuestExit> {
        self.done.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
        self.fired.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
}

/// The trust bundle of a guest's root, which its HTTPS clients check certificates against.
pub const TRUST_BUNDLE: &str = "etc/ssl/certs/ca-certificates.crt";

/// Adds the certificate `pem` to the trust bundle of the root `image` (ADR 0017). The root is the
/// run's own clone of the image, so the image itself is never changed.
pub fn trust_in(image: &std::path::Path, pem: &str) -> io::Result<()> {
    use std::io::Write;
    let bundle = image.join(TRUST_BUNDLE);
    if let Some(folder) = bundle.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&bundle)?;
    write!(file, "\n{}\n", pem.trim())
}

#[cfg(test)]
mod trust_tests {
    use super::{trust_in, TRUST_BUNDLE};

    #[test]
    fn a_certificate_is_added_to_the_bundle_after_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        trust_in(
            dir.path(),
            "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----",
        )
        .unwrap();
        let first = std::fs::read_to_string(dir.path().join(TRUST_BUNDLE)).unwrap();
        assert!(first.contains("AAA"));
        trust_in(
            dir.path(),
            "-----BEGIN CERTIFICATE-----\nBBB\n-----END CERTIFICATE-----",
        )
        .unwrap();
        let both = std::fs::read_to_string(dir.path().join(TRUST_BUNDLE)).unwrap();
        assert!(both.find("AAA").unwrap() < both.find("BBB").unwrap());
    }
}

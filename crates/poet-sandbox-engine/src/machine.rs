//! The machine and its guests: each guest a runner process that answers on a Unix socket.

use std::io;
use std::net::Shutdown;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use poet_proc::{Program, Service, ServiceState, Start, Stderr};
use poet_sandbox::{
    CloneCommand, CloneRun, CloneSource, CommandWatch, Error, Guest, GuestCommand, GuestExit,
    GuestOutcome, GuestReport, KeepOutcome, Machine, Mount, OutputSink, Stream, TerminalEvent,
    TierFeature, Unseen, Usage, World, OUTPUT_LIMIT,
};
use poet_sandbox_wire::{read_frame, write_request, Request, RunRequest, WireError};
use tempfile::TempDir;

use crate::protocol::{
    kept_files, protocol_of_runner, write_asked, write_read_ahead_file, Answer, Asked, CloneArgs,
    End, ReadAheadRange, RunnerArgs, ANSWER_LIMIT, EXIT_ENTITLEMENT, EXIT_NO_PLATFORM,
    EXIT_PROTOCOL, EXIT_USAGE, PROTOCOL,
};
use crate::refused;

/// How long a runner has to pack the world and answer after it starts. Packing takes time in
/// proportion to the bytes of the root and the grants.
const BOOT_TIMEOUT: Duration = Duration::from_secs(120);

/// First retry for a fast local start. Double up to the normal polling interval.
const FIRST_POLL: Duration = Duration::from_micros(250);
const POLL: Duration = Duration::from_millis(5);

/// How long one answer to a ping may take while the runner starts.
const PING_WAIT: Duration = Duration::from_millis(500);

/// A [`Machine`] whose guests each run their commands in belljar's process VM, in a runner process.
pub struct BelljarMachine {
    starter: Rc<Starter>,
}

/// What starts a runner: the caller's program, the runner, and where each runner's folder goes.
/// A guest keeps it too, to start the runners of its clones.
struct Starter {
    program: Box<dyn Program>,
    runner: PathBuf,
    sockets: PathBuf,
    boot_timeout: Duration,
    read_ahead: Vec<ReadAheadRange>,
}

impl BelljarMachine {
    /// A machine that starts `runner` (the binary `poet-sandbox-vm-runner`, signed with the
    /// hypervisor entitlement on macOS) with `program`, which stops it when the guest ends.
    pub fn new(program: Box<dyn Program>, runner: impl Into<PathBuf>) -> BelljarMachine {
        BelljarMachine {
            starter: Rc::new(Starter {
                program,
                runner: runner.into(),
                sockets: std::env::temp_dir(),
                boot_timeout: BOOT_TIMEOUT,
                read_ahead: Vec::new(),
            }),
        }
    }

    fn starter(&mut self) -> &mut Starter {
        Rc::get_mut(&mut self.starter).expect("set before any guest boots")
    }

    /// Puts each guest's socket and scratch folder under `folder`. A socket path is short on every
    /// system (104 bytes on macOS), so keep it short.
    pub fn with_socket_folder(mut self, folder: impl Into<PathBuf>) -> BelljarMachine {
        self.starter().sockets = folder.into();
        self
    }

    /// Changes how long a runner has to pack the world and answer.
    pub fn with_boot_timeout(mut self, timeout: Duration) -> BelljarMachine {
        self.starter().boot_timeout = timeout;
        self
    }

    /// Supplies optional image byte ranges to prefetch once via file-descriptor read-ahead
    /// (`F_RDADVISE`) when a cold world or clone runner starts, without retaining state in
    /// `poet-vm`.
    pub fn with_read_ahead(mut self, ranges: Vec<ReadAheadRange>) -> BelljarMachine {
        self.starter().read_ahead = ranges;
        self
    }
}

impl Starter {
    /// A folder of a runner's own, for its socket and anything it keeps.
    fn folder(&self) -> Result<TempDir, Error> {
        tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in(&self.sockets)
            .map_err(|source| Error::SandboxUnavailable {
                missing: format!("a folder for the guest in {}", self.sockets.display()),
                source,
            })
    }

    /// Starts the runner with `args`, and waits until it answers on `socket`.
    fn start(
        &self,
        args: Vec<std::ffi::OsString>,
        socket: &Path,
    ) -> Result<Box<dyn Service>, Error> {
        let start = Start::new(&self.runner).args(args).stderr(Stderr::Tail);
        let mut service = self.program.start(&start).map_err(|error| match error {
            poet_proc::Error::NotStarted { source, .. } => Error::SandboxUnavailable {
                missing: if source.kind() == io::ErrorKind::NotFound {
                    crate::missing_runner(&self.runner)
                } else {
                    format!("the runner {}", self.runner.display())
                },
                source,
            },
            other => Error::SandboxUnavailable {
                missing: "the runner".to_string(),
                source: io::Error::other(other.to_string()),
            },
        })?;
        wait_for_runner(&mut *service, socket, self.boot_timeout)?;
        Ok(service)
    }
}

impl Machine for BelljarMachine {
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
        refuse_a_folder_too_large(world)?;
        // The relay's authority, trusted in the world's root folder, over the root image's own
        // bundle, which is copied up first so that the authority adds to it.
        if let Some(trust) = &world.trust {
            if let Some(root_image) = &world.root_image {
                crate::compose::seed_trust_bundle(&world.image, root_image)
                    .map_err(Error::WorkspaceFailed)?;
            }
            poet_sandbox::trust_in(&world.image, trust).map_err(Error::WorkspaceFailed)?;
        }
        let folder = self.starter.folder()?;
        let socket = folder.path().join("a.sock");
        let scratch = folder.path().join("s");
        std::fs::create_dir(&scratch).map_err(|source| Error::SandboxUnavailable {
            missing: format!("a scratch folder in {}", folder.path().display()),
            source,
        })?;
        let mut args = RunnerArgs::for_world(world, socket.clone(), scratch.clone());
        if !self.starter.read_ahead.is_empty() {
            let read_ahead = folder.path().join("read-ahead.txt");
            write_read_ahead_file(&read_ahead, &self.starter.read_ahead).map_err(|source| {
                Error::SandboxUnavailable {
                    missing: format!("writing read-ahead ranges in {}", folder.path().display()),
                    source,
                }
            })?;
            args.read_ahead = Some(read_ahead);
        }
        let shared = args.shared_paths();
        let service = self.starter.start(args.to_command_line(), &socket)?;
        Ok(Box::new(BelljarGuest {
            service,
            socket,
            scratch,
            shared,
            world_peak: None,
            identities: Default::default(),
            starter: self.starter.clone(),
            _folder: folder,
        }))
    }
}

/// The most a world's image holds, which belljar maps: the folder a world is shown is packed into
/// it, so a folder that shows more than this cannot be started. The root and the grants share it,
/// so a folder a little under it may still be refused by belljar, as `guest_lost`.
const IMAGE_LIMIT: u64 = poet_vm_hvf::layout::IMAGE_MAX;

/// Refuses, before a runner starts, a world whose overlay shows more of the caller's folder than
/// an image holds, and names the biggest entries so that the caller can skip them.
fn refuse_a_folder_too_large(world: &World) -> Result<(), Error> {
    let Some(overlay) = &world.overlay else {
        return Ok(());
    };
    let Some(lower) = world
        .grants
        .iter()
        .find(|grant| grant.guest == overlay.lower)
    else {
        return Ok(());
    };
    match Unseen::new(&lower.host, &overlay.hide).weigh(IMAGE_LIMIT) {
        Some(heavy) => Err(Error::WorkspaceTooLarge {
            shown: heavy.shown,
            limit: IMAGE_LIMIT,
            largest: heavy.largest,
        }),
        None => Ok(()),
    }
}

/// Asks the runner until it answers, it ends, or the time is up.
fn wait_for_runner(
    service: &mut dyn Service,
    socket: &Path,
    timeout: Duration,
) -> Result<(), Error> {
    let deadline = Instant::now() + timeout;
    let mut pause = FIRST_POLL;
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
        thread::sleep(next_pause(
            &mut pause,
            deadline.saturating_duration_since(Instant::now()),
        ));
    }
}

fn next_pause(pause: &mut Duration, remaining: Duration) -> Duration {
    let sleep = (*pause).min(remaining);
    *pause = (*pause * 2).min(POLL);
    sleep
}

#[test]
fn polling_backs_off_without_sleeping_past_the_remaining_budget() {
    let mut pause = FIRST_POLL;
    for micros in [250, 500, 1000, 2000, 4000, 5000, 5000] {
        assert_eq!(
            next_pause(&mut pause, Duration::MAX),
            Duration::from_micros(micros)
        );
    }
    let tail = Duration::from_micros(25);
    assert_eq!(next_pause(&mut pause, tail), tail);
    assert_eq!(next_pause(&mut pause, Duration::ZERO), Duration::ZERO);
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

/// Reads a run's output until its end: each piece to the sink as it comes, and into `kept` up to
/// [`OUTPUT_LIMIT`] per stream, and the world's peak memory into `peak` when it is larger. Gives
/// the end, or the answer that is not one; `None` when the runner ended the connection first.
fn read_run(
    stream: &mut UnixStream,
    sink: Option<&OutputSink>,
    kept: &mut GuestOutcome,
    peak: &mut Option<u64>,
) -> Result<Option<Answer>, WireError> {
    loop {
        match read_answer(stream)? {
            Some(Answer::Peak { memory }) => *peak = Some(peak.map_or(memory, |p| p.max(memory))),
            Some(Answer::Output {
                stream: which,
                data,
            }) => {
                if let Some(sink) = sink {
                    sink.write(which, &data);
                }
                let into = match which {
                    Stream::Stdout => &mut kept.stdout,
                    Stream::Stderr => &mut kept.stderr,
                };
                let room = OUTPUT_LIMIT - into.len();
                kept.truncated |= data.len() > room;
                into.extend_from_slice(&data[..data.len().min(room)]);
            }
            other => return Ok(other),
        }
    }
}

/// The error for a runner that ended before it answered. The exit codes the runner documents are
/// cases of their own: no belljar platform, a command line it refused, another protocol.
fn runner_ended(service: &mut dyn Service, code: Option<i32>) -> Error {
    match code {
        Some(EXIT_ENTITLEMENT) => {
            return Error::SandboxUnavailable {
                missing: "a runner signed with the com.apple.security.hypervisor entitlement"
                    .into(),
                source: io::ErrorKind::PermissionDenied.into(),
            };
        }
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
    /// The runner's scratch folder, where it keeps worlds for clones.
    scratch: PathBuf,
    /// The shared images (root image, disks, seeds) in order, passed to clone runners.
    shared: Vec<PathBuf>,
    /// Only files written by this guest can carry a prior check to its clones.
    identities: std::collections::BTreeMap<PathBuf, ([u64; 7], bool)>,
    /// The most memory a world of this guest held at once, over its commands.
    world_peak: Option<u64>,
    starter: Rc<Starter>,
    _folder: TempDir,
}

impl BelljarGuest {
    fn keep_mode(&mut self, command: &GuestCommand, writable: bool) -> Result<KeepOutcome, Error> {
        let run = run_request(command);
        let request = if writable {
            Asked::WritableKeep(run)
        } else {
            Asked::Keep(run)
        };
        let mut stream = self.ask_runner(&request)?;
        let answer = match answer_or_stop(&mut stream, command) {
            Ok(Ok(answer)) => answer,
            Ok(Err(stopped)) => return Ok(KeepOutcome::Ended(bare(stopped))),
            Err(error) => return Err(self.lost(error)),
        };
        match answer {
            Some(Answer::Kept {
                number,
                digest,
                checked,
                memory,
                output,
            }) => {
                let (state, image) = kept_files(&self.scratch, number);
                self.identities.insert(state.clone(), (checked, writable));
                Ok(KeepOutcome::Kept(CloneSource {
                    digest: digest.iter().map(|b| format!("{b:02x}")).collect(),
                    memory,
                    output,
                    command: vec![],
                    state,
                    image,
                }))
            }
            Some(Answer::Ran { end, .. }) => {
                let exit = exit_of(end, |detail| self.lost(detail))?;
                Ok(KeepOutcome::Ended(bare(exit)))
            }
            None => Err(self.lost("the runner ended before the command waited")),
            Some(other) => Err(self.lost(format!("the runner answered a keep with {other:?}"))),
        }
    }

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
        self.ask_runner(&Asked::Wire(request.clone()))
    }

    fn ask_runner(&mut self, asked: &Asked) -> Result<UnixStream, Error> {
        let mut stream = self.connect()?;
        write_asked(&mut stream, asked).map_err(|e| self.lost(e))?;
        Ok(stream)
    }
}

/// Reads the answer to a command on `stream`, ending the connection when the command's limit or
/// interruption passes first: `Ok(Err(exit))` says how the watch stopped it.
fn answer_or_stop(
    stream: &mut UnixStream,
    command: &GuestCommand,
) -> Result<Result<Option<Answer>, GuestExit>, io::Error> {
    let connection = stream.try_clone()?;
    let watch = CommandWatch::start(command, move || {
        let _ = connection.shutdown(Shutdown::Both);
    });
    let answer = read_answer(stream);
    let fired = watch.finish();
    match (answer, fired) {
        // The run's own answer came first, so it is the outcome.
        (Ok(Some(answer)), _) => Ok(Ok(Some(answer))),
        (_, Some(stopped)) => Ok(Err(stopped)),
        (Ok(None), None) => Ok(Ok(None)),
        (Err(error), None) => Err(io::Error::other(error.to_string())),
    }
}

/// An outcome with no output.
fn bare(exit: GuestExit) -> GuestOutcome {
    GuestOutcome {
        exit,
        stdout: vec![],
        stderr: vec![],
        truncated: false,
    }
}

/// `SIGKILL`, which ends a world past its memory ceiling, as Linux's out-of-memory killer ends a
/// process.
const SIGKILL: i32 = 9;

/// The exit of a run that ended as `end`, or the error of one that could not run.
fn exit_of(end: End, lost: impl FnOnce(String) -> Error) -> Result<GuestExit, Error> {
    match end {
        End::Code(code) => Ok(GuestExit::Code(code)),
        End::NotStarted(reason) => Ok(GuestExit::NotStarted(reason)),
        End::UnknownCall(nr) => Err(refused(TierFeature::SystemCall(nr))),
        End::KeepRefused => Err(refused(TierFeature::Clones)),
        // Linux's out-of-memory killer ends a process with `SIGKILL`.
        End::OutOfMemory => Ok(GuestExit::Signal(SIGKILL)),
        End::Failed(detail) => Err(lost(format!("the run failed: {detail}"))),
    }
}

/// Read only workspace metadata after the runner has stopped. No path in the layer
/// is opened on the host. A clone's private folder goes away after this read.
fn clone_changes(
    image: &Path,
    shared: &[PathBuf],
    layer: &Path,
) -> io::Result<poet_sandbox::Changeset> {
    use poet_sandbox::{Change, Changeset, Kind};
    use poet_vm_image::layer::{Change as Edit, LayerView};

    let invalid = |e: &dyn std::fmt::Display| io::Error::other(e.to_string());
    let shared_refs: Vec<&Path> = shared.iter().map(PathBuf::as_path).collect();
    let mapped = poet_vm_layer::MappedImage::open_with(image, None, &shared_refs)
        .map_err(|e| invalid(&e))?;
    let image = mapped.image();
    let file = std::fs::File::open(layer)?;
    // SAFETY: this file belongs to this clone's private scratch directory.
    // Its sole writer has stopped, and the folder outlives this mapping.
    let bytes = unsafe { memmap2::Mmap::map(&file) }?;
    let view = LayerView::open(&bytes, &image).map_err(|e| invalid(&e))?;
    view.verify().map_err(|e| invalid(&e))?;
    let mut changes = Changeset::default();
    let mut record = |path: &[u8], edit: Edit<'_>| -> io::Result<()> {
        let Some(relative) = path.strip_prefix(b"work/") else {
            return Ok(());
        };
        let relative = std::str::from_utf8(relative).map_err(io::Error::other)?;
        if relative.split('/').any(|p| matches!(p, "" | "." | "..")) {
            return Err(io::Error::other("invalid workspace path in clone layer"));
        }
        let before = image.find(path).map_err(|e| invalid(&e))?.map(|e| e.kind());
        let kind = match edit {
            Edit::Removed => {
                let old = match before {
                    Some(poet_vm_image::Kind::File) => Kind::File,
                    Some(poet_vm_image::Kind::Symlink) => Kind::Symlink,
                    Some(poet_vm_image::Kind::Folder) => Kind::Directory,
                    _ => return Err(io::Error::other("unknown removed clone entry")),
                };
                changes.deleted.push(Change::new(relative, old));
                return Ok(());
            }
            Edit::Folder { .. } if before == Some(poet_vm_image::Kind::Folder) => return Ok(()),
            Edit::Folder { .. } => Kind::Directory,
            Edit::File { .. } => Kind::File,
            Edit::Symlink { .. } => Kind::Symlink,
            Edit::Node { .. } => return Err(io::Error::other("unsupported node in clone receipt")),
        };
        let list = if before.is_some() {
            &mut changes.changed
        } else {
            &mut changes.added
        };
        list.push(Change::new(relative, kind));
        Ok(())
    };
    let mut result = Ok(());
    view.changes(&mut |path, edit| {
        if result.is_ok() {
            result = record(path, edit);
        }
    })
    .map_err(|e| invalid(&e))?;
    result?;
    changes.added.sort();
    changes.changed.sort();
    changes.deleted.sort();
    Ok(changes)
}

/// A clone that runs in a runner of its own.
struct BelljarClone {
    service: Box<dyn Service>,
    stream: UnixStream,
    watch: CommandWatch,
    image: Option<PathBuf>,
    shared: Vec<PathBuf>,
    folder: TempDir,
}

impl CloneRun for BelljarClone {
    fn wait(self: Box<Self>) -> Result<(GuestOutcome, Usage), Error> {
        let (outcome, usage, _) = self.wait_with_changes()?;
        Ok((outcome, usage))
    }

    fn wait_with_changes(
        mut self: Box<Self>,
    ) -> Result<(GuestOutcome, Usage, poet_sandbox::Changeset), Error> {
        let answer = read_answer(&mut self.stream);
        let fired = self.watch.finish();
        let lost = |service: &mut Box<dyn Service>, detail: String| {
            Error::GuestLost(io::Error::other(format!(
                "{detail}{}",
                tail(&mut **service)
            )))
        };
        let outcome = match (answer, fired) {
            (
                Ok(Some(Answer::Ran {
                    end,
                    stdout,
                    stderr,
                    truncated,
                })),
                _,
            ) => match exit_of(end, |detail| lost(&mut self.service, detail)) {
                Ok(exit) => Ok(GuestOutcome {
                    exit,
                    stdout,
                    stderr,
                    truncated,
                }),
                Err(error) => Err(error),
            },
            (_, Some(stopped)) => Ok(bare(stopped)),
            (Ok(None), None) => Err(lost(
                &mut self.service,
                "the clone's runner ended before the clone did".to_string(),
            )),
            (Ok(Some(other)), None) => Err(lost(
                &mut self.service,
                format!("the clone's runner answered with {other:?}"),
            )),
            (Err(error), None) => Err(lost(&mut self.service, error.to_string())),
        };
        let stopped = self
            .service
            .stop()
            .map(Usage::from)
            .map_err(|error| Error::GuestLost(io::Error::other(error.to_string())));
        let outcome = outcome?;
        let usage = stopped?;
        let changes = match (&self.image, outcome.exit) {
            (Some(image), GuestExit::Code(_)) => {
                clone_changes(image, &self.shared, &self.folder.path().join("clone.layer"))
                    .map_err(Error::GuestLost)?
            }
            _ => Default::default(),
        };
        Ok((outcome, usage, changes))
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

impl BelljarGuest {
    /// Reads a command's output and its end from `stream`, its limit and its interruption watched:
    /// either ends the connection, and the runner then cancels the run.
    fn output_and_end(
        &mut self,
        stream: &mut UnixStream,
        command: &GuestCommand,
    ) -> Result<GuestOutcome, Error> {
        // The watch ends the connection when the command's limit or interruption passes, and the
        // runner then cancels the run.
        let connection = stream.try_clone().map_err(|e| self.lost(e))?;
        let watch = CommandWatch::start(command, move || {
            let _ = connection.shutdown(Shutdown::Both);
        });
        let mut kept = bare(GuestExit::Code(0));
        let answer = read_run(
            stream,
            command.output.as_ref(),
            &mut kept,
            &mut self.world_peak,
        );
        let fired = watch.finish();
        let end = match (answer, fired) {
            // The run's own answer came first, so it is the outcome.
            (Ok(Some(Answer::Ran { end, .. })), _) => end,
            // Stopped: its output so far is the outcome's.
            (_, Some(stopped)) => {
                kept.exit = stopped;
                return Ok(kept);
            }
            (Ok(None), None) => return Err(self.lost("the runner ended before the command did")),
            (Ok(Some(other)), None) => {
                return Err(self.lost(format!("the runner answered a run with {other:?}")))
            }
            (Err(error), None) => return Err(self.lost(error)),
        };
        kept.exit = exit_of(end, |detail| self.lost(detail))?;
        Ok(kept)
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
        self.output_and_end(&mut stream, command)
    }

    fn terminal(
        &mut self,
        command: &GuestCommand,
        rows: u16,
        cols: u16,
        events: std::sync::mpsc::Receiver<TerminalEvent>,
    ) -> Result<GuestOutcome, Error> {
        let request = Request::Terminal {
            run: run_request(command),
            rows,
            cols,
        };
        let mut stream = self.ask(&request)?;
        // The caller's keys and sizes go to the runner on the same connection, until the command
        // ends.
        let mut forward = stream.try_clone().map_err(|e| self.lost(e))?;
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = done.clone();
        let forwarder = thread::spawn(move || {
            use std::sync::atomic::Ordering;
            use std::sync::mpsc::RecvTimeoutError;
            while !stop.load(Ordering::SeqCst) {
                let request = match events.recv_timeout(POLL) {
                    Ok(TerminalEvent::Input(data)) => Request::Input(data),
                    Ok(TerminalEvent::Resize { rows, cols }) => Request::Resize { rows, cols },
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                if write_request(&mut forward, &request).is_err() {
                    return;
                }
            }
        });
        let outcome = self.output_and_end(&mut stream, command);
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        // Closing the connection ends the runner's reader of keys.
        let _ = stream.shutdown(Shutdown::Both);
        let _ = forwarder.join();
        outcome
    }

    fn keep(&mut self, command: &GuestCommand) -> Result<KeepOutcome, Error> {
        self.keep_mode(command, false)
    }

    fn keep_writable(&mut self, command: &GuestCommand) -> Result<KeepOutcome, Error> {
        self.keep_mode(command, true)
    }

    fn start_clone(
        &mut self,
        source: &CloneSource,
        command: &CloneCommand,
    ) -> Result<Box<dyn CloneRun>, Error> {
        let folder = self.starter.folder()?;
        let socket = folder.path().join("a.sock");
        let mut args = CloneArgs {
            socket: socket.clone(),
            state: source.state.clone(),
            image: source.image.clone(),
            shared: self.shared.clone(),
            priority: command.priority,
            read_ahead: None,
        };
        if !self.starter.read_ahead.is_empty() {
            let read_ahead = folder.path().join("read-ahead.txt");
            write_read_ahead_file(&read_ahead, &self.starter.read_ahead).map_err(|source| {
                Error::SandboxUnavailable {
                    missing: format!("writing read-ahead ranges in {}", folder.path().display()),
                    source,
                }
            })?;
            args.read_ahead = Some(read_ahead);
        }
        let mut service = self.starter.start(args.to_command_line(), &socket)?;
        let sent = UnixStream::connect(&socket).and_then(|mut stream| {
            let request = match self.identities.get(&source.state) {
                Some((words, true)) => Asked::WritableClone(*words, command.input.clone()),
                Some((words, false)) => Asked::CheckedClone(*words, command.input.clone()),
                None => Asked::Clone(command.input.clone()),
            };
            write_asked(&mut stream, &request).map_err(|e| io::Error::other(e.to_string()))?;
            Ok(stream)
        });
        let stream = match sent {
            Ok(stream) => stream,
            Err(error) => {
                let error = Error::GuestLost(io::Error::other(format!(
                    "the clone's runner: {error}{}",
                    tail(&mut *service)
                )));
                let _ = service.stop();
                return Err(error);
            }
        };
        // The watch runs from the clone's start, so a clone's limit does not wait for the clones
        // waited for before it.
        let connection = stream.try_clone().map_err(|e| self.lost(e))?;
        let watch = CommandWatch::start(&command.limits(), move || {
            let _ = connection.shutdown(Shutdown::Both);
        });
        Ok(Box::new(BelljarClone {
            service,
            stream,
            watch,
            image: self
                .identities
                .get(&source.state)
                .filter(|(_, writable)| *writable)
                .map(|_| source.image.clone()),
            shared: self.shared.clone(),
            folder,
        }))
    }

    fn stop(mut self: Box<Self>) -> Result<Usage, Error> {
        let world_peak = self.world_peak;
        self.service
            .stop()
            .map(|stopped| Usage {
                world_peak_memory: world_peak,
                ..Usage::from(stopped)
            })
            .map_err(|error| Error::GuestLost(io::Error::other(error.to_string())))
    }
}

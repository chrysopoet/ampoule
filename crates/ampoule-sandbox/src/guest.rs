//! The machine: a guest that commands run in, and the checks that decide whether it may be used.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use sequester::NotStarted;

use crate::{Error, PolicyProblem, StartCheckFailure};

/// The most output of each stream that a guest returns for one command, in bytes. More is dropped
/// and [`GuestOutcome::truncated`] says so.
pub const OUTPUT_LIMIT: usize = 16 << 20;

/// What a guest may do with a host folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read only.
    ReadOnly,
    /// Read and write.
    ReadWrite,
}

/// A host folder that a guest may see, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// The folder on the host.
    pub host: PathBuf,
    /// Where it is mounted in the guest: an absolute path of letters, digits, `/`, `.`, `_` and `-`.
    pub guest: String,
    /// What the guest may do with it.
    pub access: Access,
}

/// A read-only disk that the guest mounts at `guest`: an image file and its sidecar on the host,
/// which the machine attaches as two block devices, the sidecar first. The guest's first process
/// mounts the sidecar read-only, with the image as its extra device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// The image file on the host: the data. The machine attaches it read-only and never writes to
    /// it.
    pub image: PathBuf,
    /// The sidecar on the host: the file system the guest mounts, which reads the image's data.
    /// Attached read-only too.
    pub sidecar: PathBuf,
    /// The guest's path for it, as a grant's is.
    pub guest: String,
}

impl Disk {
    /// The disk of `image`, with its sidecar where [`crate::sidecar_path`] puts it.
    pub fn of(image: PathBuf, guest: String) -> Disk {
        let sidecar = crate::sidecar_path(&image);
        Disk {
            image,
            sidecar,
            guest,
        }
    }
}

/// What a guest is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct World {
    /// The folder that is the guest's root. With [`World::root_image`] it is the upper folder of
    /// the root, in overlayfs's form, over that image.
    pub image: PathBuf,
    /// The carboy image the root lies over, read in place, with the world's changes written to
    /// [`World::image`]. A sandbox always gives one; `None`, which a machine's own tests use, makes
    /// the folder the whole root.
    pub root_image: Option<PathBuf>,
    /// The SHA-256 of the image, in lowercase hex, as the image's build states it. The
    /// receipt records it; ampoule does not check it against the folder.
    pub image_digest: String,
    /// The host folders the guest sees. It sees no other, and has no network device.
    pub grants: Vec<Grant>,
    /// The read-only disks the guest has, in the order the machine attaches them.
    pub disks: Vec<Disk>,
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// The Unix socket of the relay that carries the guest's requests, reached by the guest
    /// at vsock port 6000. `None` gives the guest no way out at all.
    pub relay: Option<PathBuf>,
    /// A certificate, in PEM, that the guest's HTTPS clients must trust: the relay's authority for
    /// this run. The adapter adds it to the trust bundle of the guest's root, which is the
    /// run's own clone of the image. `None` adds nothing.
    pub trust: Option<String>,
    /// The host ports the guest may reach, each with the Unix socket of its link on the
    /// host; the guest reaches each at its own `127.0.0.1` and the same port.
    pub ports: Vec<(u16, PathBuf)>,
    /// The loopback port in the guest where the agent takes requests to the relay. No
    /// host port may be it.
    pub proxy_port: u16,
    /// The overlay the guest mounts over a layer's folders, when the workspace is a layer. Its
    /// folders are guest paths of two grants.
    pub overlay: Option<Overlay>,
}

/// An overlay the guest mounts: `lower` read-only under `upper`, at `target`. Every path
/// is a guest path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlay {
    /// Where it is mounted.
    pub target: String,
    /// The read-only folder under it.
    pub lower: String,
    /// The folder its changes are written to.
    pub upper: String,
    /// The overlay's work folder, on the file system of `upper`.
    pub work: String,
    /// What the guest is not shown of `lower`.
    pub hide: crate::Hide,
    /// The carboy images the guest sees under `target`, each read only at its path, its writes
    /// going to `upper`.
    pub seeds: Vec<OverlaySeed>,
}

/// A carboy image an overlay shows, read only, at `path` under its target. What the guest writes
/// there goes to the overlay's upper folder at the same path, never to the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlaySeed {
    /// Where it shows, relative to the overlay's target, as [`crate::is_seed_path`] accepts.
    pub path: String,
    /// The image file on the host.
    pub image: PathBuf,
}

impl World {
    /// What the guest must report as mounted: the grants, and each disk as a read-only grant. The
    /// start checks compare the guest with this.
    pub fn expected_mounts(&self) -> Vec<Grant> {
        self.grants
            .iter()
            .cloned()
            .chain(self.disks.iter().map(|disk| Grant {
                host: disk.image.clone(),
                guest: disk.guest.clone(),
                access: Access::ReadOnly,
            }))
            .chain(self.overlay.iter().map(|overlay| Grant {
                host: PathBuf::new(),
                guest: overlay.target.clone(),
                access: Access::ReadWrite,
            }))
            .collect()
    }

    /// Checks that the world can be made: every guest path is valid and used once, and every folder
    /// (the image and each grant's) and each disk's two files exist. An adapter may rely on this having
    /// passed.
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |problem| Err(Error::PolicyInvalid(problem));
        let mut seen: Vec<&str> = vec![];
        for disk in &self.disks {
            let path = disk.guest.as_str();
            if !is_guest_path(path) {
                return invalid(PolicyProblem::GuestPath(disk.guest.clone()));
            }
            if seen.contains(&path) {
                return invalid(PolicyProblem::DuplicateGuestPath(disk.guest.clone()));
            }
            seen.push(path);
            for file in [&disk.image, &disk.sidecar] {
                if !file.is_file() {
                    return invalid(PolicyProblem::FileMissing(file.clone()));
                }
            }
        }
        if let Some(overlay) = &self.overlay {
            for path in [
                &overlay.target,
                &overlay.lower,
                &overlay.upper,
                &overlay.work,
            ] {
                if !is_guest_path(path) {
                    return invalid(PolicyProblem::GuestPath(path.clone()));
                }
            }
            for seed in &overlay.seeds {
                if !crate::is_seed_path(&seed.path) {
                    return invalid(PolicyProblem::BadSeedPath(seed.path.clone()));
                }
                if !seed.image.is_file() {
                    return invalid(PolicyProblem::FileMissing(seed.image.clone()));
                }
            }
            seen.push(overlay.target.as_str());
        }
        for grant in &self.grants {
            let path = grant.guest.as_str();
            if !is_guest_path(path) {
                return invalid(PolicyProblem::GuestPath(grant.guest.clone()));
            }
            if seen.contains(&path) {
                return invalid(PolicyProblem::DuplicateGuestPath(grant.guest.clone()));
            }
            seen.push(path);
            if !grant.host.is_dir() {
                return invalid(PolicyProblem::FolderMissing(grant.host.clone()));
            }
        }
        if !self.image.is_dir() {
            return invalid(PolicyProblem::FolderMissing(self.image.clone()));
        }
        if self.proxy_port == 0 {
            return invalid(PolicyProblem::BadProxyPort(self.proxy_port));
        }
        let mut ports: Vec<u16> = vec![];
        for (port, _) in &self.ports {
            if !host_port_allowed(*port, self.proxy_port) || ports.contains(port) {
                return invalid(PolicyProblem::BadPort(port.to_string()));
            }
            ports.push(*port);
        }
        let digest_ok = self.image_digest.len() == 64
            && self
                .image_digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !digest_ok {
            return invalid(PolicyProblem::BadImageDigest(self.image_digest.clone()));
        }
        Ok(())
    }
}

/// Whether a host port may be granted beside the guest's proxy port `proxy_port`:
/// any but 0 and the proxy port.
pub fn host_port_allowed(port: u16, proxy_port: u16) -> bool {
    port != 0 && port != proxy_port
}

/// A guest path as [`is_guest_path`] accepts it, as a regular expression for a schema: one or more
/// `/` and a name of letters, digits, `.`, `_` and `-` that is not `.` or `..`.
pub const GUEST_PATH_PATTERN: &str =
    r"^(/([A-Za-z0-9_-][A-Za-z0-9._-]*|\.[A-Za-z0-9_-][A-Za-z0-9._-]*|\.\.[A-Za-z0-9._-]+))+$";

/// Whether `path` is a guest path a grant may have: canonical and absolute, one or more `/` and a
/// name, each name of letters, digits, `.`, `_` and `-`, and none of them `.` or `..`. A mount is
/// reported by the guest in this form, so the start checks can compare it with the grant.
pub fn is_guest_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    rest.split('/').all(|name| {
        !name.is_empty()
            && name != "."
            && name != ".."
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    })
}

/// A stream of a command's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// Where a command's output goes as it comes: called with each piece, with its stream, in
/// the order the command wrote it on that stream. It gets all the output, also past
/// [`OUTPUT_LIMIT`].
#[derive(Clone)]
pub struct OutputSink(Arc<Write>);

/// What an [`OutputSink`] calls.
type Write = dyn Fn(Stream, &[u8]) + Send + Sync;

impl OutputSink {
    /// A sink that calls `write` with each piece.
    pub fn new(write: impl Fn(Stream, &[u8]) + Send + Sync + 'static) -> OutputSink {
        OutputSink(Arc::new(write))
    }

    /// Gives `data`, a piece of `stream`, to the sink.
    pub fn write(&self, stream: Stream, data: &[u8]) {
        (self.0)(stream, data)
    }
}

impl std::fmt::Debug for OutputSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OutputSink")
    }
}

/// A command to run in a guest: started directly, with no shell.
#[derive(Debug, Clone, Default)]
pub struct GuestCommand {
    /// The program and its arguments.
    pub argv: Vec<OsString>,
    /// The folder to run in, in the guest.
    pub dir: Option<String>,
    /// Variables to set, on top of the guest's.
    pub env: Vec<(OsString, OsString)>,
    /// How long the command may run. At the limit the guest stops it, and `exec` returns
    /// [`GuestExit::TimedOut`] with the output so far.
    pub timeout: Option<Duration>,
    /// Set by the caller when it is interrupted (as on Ctrl-C). A set flag stops the command, and
    /// `exec` returns [`GuestExit::Interrupted`].
    pub interrupted: Option<Arc<AtomicBool>>,
    /// Where the output goes as it comes, besides the outcome. `None` keeps it only in the
    /// outcome.
    pub output: Option<OutputSink>,
}

impl GuestCommand {
    /// A command of these arguments, with nothing else set.
    pub fn new<S: Into<OsString>>(argv: impl IntoIterator<Item = S>) -> GuestCommand {
        GuestCommand {
            argv: argv.into_iter().map(Into::into).collect(),
            ..GuestCommand::default()
        }
    }
}

/// What the caller of a terminal run sends while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// Bytes typed into the terminal.
    Input(Vec<u8>),
    /// The terminal has a new size.
    Resize {
        /// Rows.
        rows: u16,
        /// Columns.
        cols: u16,
    },
}

/// How a command in a guest ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuestExit {
    /// It exited with this code.
    Code(i32),
    /// This signal ended it.
    Signal(i32),
    /// It was not started, and nothing ran.
    NotStarted(NotStarted),
    /// It ran past its time limit, and was stopped.
    TimedOut,
    /// Its caller was interrupted, and it was stopped.
    Interrupted,
}

/// How often a [`CommandWatch`] looks at the clock and at the interruption flag.
const WATCH_POLL: Duration = Duration::from_millis(10);

/// Watches one command's time limit and its caller's interruption flag, as every adapter of
/// [`Guest`] must: when either passes, it calls the adapter's `on_stop` once (which ends the wait
/// for the command, such as by closing its connection) and remembers how the command was
/// stopped. The rule is in one place, so every tier stops a command alike.
pub struct CommandWatch {
    done: Arc<AtomicBool>,
    fired: Arc<std::sync::Mutex<Option<GuestExit>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl CommandWatch {
    /// Starts watching `command`'s time limit and interruption flag. With neither, it watches
    /// nothing and never stops the command.
    pub fn start(command: &GuestCommand, on_stop: impl FnOnce() + Send + 'static) -> CommandWatch {
        use std::sync::atomic::Ordering;
        let done = Arc::new(AtomicBool::new(false));
        let fired: Arc<std::sync::Mutex<Option<GuestExit>>> = Arc::default();
        let deadline = command
            .timeout
            .map(|limit| std::time::Instant::now() + limit);
        let interrupted = command.interrupted.clone();
        let (flag_done, flag_fired) = (done.clone(), fired.clone());
        let handle = std::thread::spawn(move || {
            while !flag_done.load(Ordering::SeqCst) {
                let stopped = if interrupted
                    .as_ref()
                    .is_some_and(|f| f.load(Ordering::SeqCst))
                {
                    Some(GuestExit::Interrupted)
                } else if deadline.is_some_and(|at| std::time::Instant::now() >= at) {
                    Some(GuestExit::TimedOut)
                } else {
                    None
                };
                if let Some(stopped) = stopped {
                    *flag_fired.lock().unwrap_or_else(|p| p.into_inner()) = Some(stopped);
                    on_stop();
                    return;
                }
                // Woken at once by `finish`, so a command that ends costs no wait here.
                std::thread::park_timeout(WATCH_POLL);
            }
        });
        CommandWatch {
            done,
            fired,
            handle: Some(handle),
        }
    }

    /// Ends the watch, and gives how it stopped the command, if it did.
    pub fn finish(mut self) -> Option<GuestExit> {
        self.done.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
        self.fired.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
}

/// What a command in a guest produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestOutcome {
    /// How it ended.
    pub exit: GuestExit,
    /// Its standard output, up to [`OUTPUT_LIMIT`].
    pub stdout: Vec<u8>,
    /// Its standard error, up to [`OUTPUT_LIMIT`].
    pub stderr: Vec<u8>,
    /// Whether either stream was cut at the limit.
    pub truncated: bool,
}

/// A host folder mounted in a guest, as the guest reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// Where it is mounted in the guest.
    pub path: String,
    /// Whether the guest may not write to it.
    pub read_only: bool,
}

/// What a guest reports about itself, for the start checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestReport {
    /// The identity of the agent's build.
    pub build: String,
    /// Its network interfaces, without the loopback one.
    pub interfaces: Vec<String>,
    /// Its host folders.
    pub mounts: Vec<Mount>,
}

/// A running world kept where its command waits for its standard input: what clones start from
/// ([`Guest::keep`], [`Guest::start_clone`]). The tier that kept it holds its files while the guest
/// that kept it runs, and removes them when it stops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneSource {
    /// The SHA-256 of the kept state, in lowercase hex: what a clone's receipt names.
    pub digest: String,
    /// The bytes of the world's memory it keeps.
    pub memory: u64,
    /// What the command wrote before it waited, both streams together.
    pub output: Vec<u8>,
    /// The command that was kept, as a receipt records it. The sandbox session sets it.
    pub command: Vec<String>,
    /// The tier's file of the world's state.
    pub state: PathBuf,
    /// The tier's image of the world's files, as the command saw them when it was kept: what
    /// every clone sees.
    pub image: PathBuf,
}

/// How [`Guest::keep`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeepOutcome {
    /// The command waited for its standard input, and the world is kept there.
    Kept(CloneSource),
    /// The command ended, or was not started, before it waited: nothing is kept.
    Ended(GuestOutcome),
}

/// A clone to start from a [`CloneSource`]: its own standard input, and a command's limits.
#[derive(Debug, Clone, Default)]
pub struct CloneCommand {
    /// What the kept command reads on its standard input, then the end of it.
    pub input: Vec<u8>,
    /// How long the clone may run, from its start. At the limit it is stopped, and
    /// [`CloneRun::wait`] gives [`GuestExit::TimedOut`].
    pub timeout: Option<Duration>,
    /// Set by the caller when it is interrupted. A set flag stops the clone, and
    /// [`CloneRun::wait`] gives [`GuestExit::Interrupted`].
    pub interrupted: Option<Arc<AtomicBool>>,
    /// How the clone stands against other work on the machine for a processor. A tier that cannot
    /// set it runs the clone as its caller's own work.
    pub priority: ClonePriority,
}

/// How a clone's processors stand against other work on the machine when both want one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ClonePriority {
    /// As the caller's own work.
    #[default]
    Normal,
    /// Work the caller waits for, but not at once: below the caller's own work, never above it.
    Utility,
    /// Work no one waits for yet, such as a fork on a predicted call: it runs on what the machine
    /// has spare, so the caller's own work keeps its speed.
    Background,
}

impl ClonePriority {
    /// Its name: `normal`, `utility` or `background`.
    pub fn as_str(self) -> &'static str {
        match self {
            ClonePriority::Normal => "normal",
            ClonePriority::Utility => "utility",
            ClonePriority::Background => "background",
        }
    }

    /// The priority of that name, or `None`.
    pub fn from_name(name: &str) -> Option<ClonePriority> {
        [
            ClonePriority::Normal,
            ClonePriority::Utility,
            ClonePriority::Background,
        ]
        .into_iter()
        .find(|p| p.as_str() == name)
    }
}

impl CloneCommand {
    /// A clone that reads `input`, with no limit.
    pub fn new(input: impl Into<Vec<u8>>) -> CloneCommand {
        CloneCommand {
            input: input.into(),
            ..CloneCommand::default()
        }
    }

    /// The limits of this clone as a command's, for a [`CommandWatch`].
    pub fn limits(&self) -> GuestCommand {
        GuestCommand {
            timeout: self.timeout,
            interrupted: self.interrupted.clone(),
            ..GuestCommand::default()
        }
    }
}

/// A clone that runs, in a process of its own, beside the guest that kept its source and the other
/// clones.
pub trait CloneRun {
    /// Waits until the clone's command ends, ends the clone, and gives how the command ended and the
    /// memory the clone held. Its output is both of its streams together, as standard output.
    fn wait(self: Box<Self>) -> Result<(GuestOutcome, Usage), Error>;

    /// Also report this clone's workspace changes. Read-only clones have none.
    fn wait_with_changes(
        self: Box<Self>,
    ) -> Result<(GuestOutcome, Usage, crate::Changeset), Error> {
        let (outcome, usage) = self.wait()?;
        Ok((outcome, usage, crate::Changeset::default()))
    }
}

/// Boots guests. An adapter drives a virtual machine monitor; it decides nothing about access.
pub trait Machine {
    /// Boots a guest that is made of `world` and answers its agent. The guest is not checked yet:
    /// call [`boot_checked`], never this, to get one that may be used.
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error>;
}

/// A booted guest.
pub trait Guest {
    /// Asks the agent what the guest looks like.
    fn check(&mut self) -> Result<GuestReport, Error>;

    /// Runs `command` in the guest to its end, and returns what it produced. A guest that ends first
    /// is [`Error::GuestLost`].
    fn exec(&mut self, command: &GuestCommand) -> Result<GuestOutcome, Error>;

    /// Runs `command` on a terminal of `rows` and `cols` in the guest: `events` carries the
    /// input and the new sizes until the command ends; what the terminal shows goes to the command's
    /// sink, as standard output. The outcome is as for [`Guest::exec`].
    fn terminal(
        &mut self,
        command: &GuestCommand,
        rows: u16,
        cols: u16,
        events: std::sync::mpsc::Receiver<TerminalEvent>,
    ) -> Result<GuestOutcome, Error>;

    /// Runs `command` until it reads its standard input with none given, and keeps the world
    /// there, so clones go on from that point ([`Guest::start_clone`]). The command's writes fail,
    /// so it changes nothing. A command that ends first is [`KeepOutcome::Ended`]. A tier that
    /// cannot keep this world is [`Error::TierUnsupported`] with [`crate::TierFeature::Clones`].
    fn keep(&mut self, command: &GuestCommand) -> Result<KeepOutcome, Error>;

    /// Keep a private writable layer. Refuse on tiers without this capability.
    fn keep_writable(&mut self, _command: &GuestCommand) -> Result<KeepOutcome, Error> {
        Err(Error::TierUnsupported {
            tier: "guest",
            feature: crate::TierFeature::Clones,
        })
    }

    /// Starts a clone of `source`, which this guest kept, in a process of its own: the kept
    /// command goes on from where it waited, reading `command`'s input, until it ends. It returns
    /// once the clone runs, so many clones run at once. Writes follow the mode of the kept command.
    fn start_clone(
        &mut self,
        source: &CloneSource,
        command: &CloneCommand,
    ) -> Result<Box<dyn CloneRun>, Error>;

    /// Ends the guest, and with it everything that runs in it, and returns the memory it held
    ///.
    fn stop(self: Box<Self>) -> Result<Usage, Error>;
}

/// The memory a guest's world held, from its boot until it was stopped, in bytes. Each
/// figure means what the supervisor's [`sequester::Stopped`] says of the process that holds the world,
/// and is `None` where the system gives none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// The largest resident memory of the process that holds the world, when the system gives it.
    pub peak_memory: Option<u64>,
    /// On macOS, its lifetime peak physical footprint.
    pub peak_footprint: Option<u64>,
    /// On Linux and Windows, the sum of the peak resident memory of its group's processes.
    pub group_peak_memory: Option<u64>,
    /// On macOS, the sum of the lifetime peak footprints of its group's processes.
    pub group_peak_footprint: Option<u64>,
    /// The most memory the world itself held at once, apart from the process that holds it, when
    /// the machine reports it, over the guest's commands.
    pub world_peak_memory: Option<u64>,
}

impl From<sequester::Stopped> for Usage {
    fn from(stopped: sequester::Stopped) -> Usage {
        Usage {
            peak_memory: stopped.peak_memory,
            peak_footprint: stopped.peak_footprint,
            group_peak_memory: stopped.group_peak_memory,
            group_peak_footprint: stopped.group_peak_footprint,
            world_peak_memory: None,
        }
    }
}

/// Decides whether a guest's report is what the policy allows: no network interface, mounts that are
/// exactly the grants with their access, and the agent build that was expected. The first thing
/// found wrong is the error.
pub fn verify_start(
    report: &GuestReport,
    grants: &[Grant],
    expected_build: &str,
) -> Result<(), StartCheckFailure> {
    // First: an agent of another build, such as one in an old image, may not set up what the later
    // checks look for, and its own build is then the cause to report.
    if report.build != expected_build {
        return Err(StartCheckFailure::AgentBuild {
            found: report.build.clone(),
        });
    }
    if let Some(name) = report.interfaces.first() {
        return Err(StartCheckFailure::NetworkInterface(name.clone()));
    }
    for mount in &report.mounts {
        match grants.iter().find(|grant| grant.guest == mount.path) {
            None => return Err(StartCheckFailure::UnexpectedMount(mount.path.clone())),
            Some(grant) if (grant.access == Access::ReadOnly) != mount.read_only => {
                return Err(StartCheckFailure::WrongAccess(mount.path.clone()))
            }
            Some(_) => {}
        }
    }
    for grant in grants {
        if !report.mounts.iter().any(|mount| mount.path == grant.guest) {
            return Err(StartCheckFailure::MissingMount(grant.guest.clone()));
        }
    }
    Ok(())
}

/// Validates the world, boots a guest and checks it: the only way to get a guest that may run a command. A guest that
/// fails a check is stopped before this returns, and the error is
/// [`Error::StartCheckFailed`].
pub fn boot_checked(
    machine: &dyn Machine,
    world: &World,
    expected_build: &str,
) -> Result<(Box<dyn Guest>, GuestReport), Error> {
    world.validate()?;
    let mut guest = machine.boot(world)?;
    let verdict = guest.check().and_then(|report| {
        verify_start(&report, &world.expected_mounts(), expected_build)
            .map(|()| report)
            .map_err(Error::StartCheckFailed)
    });
    match verdict {
        Ok(report) => Ok((guest, report)),
        Err(error) => {
            // The check's own error is what matters; a failed stop adds nothing to it.
            let _ = guest.stop();
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(guest: &str, access: Access) -> Grant {
        Grant {
            host: PathBuf::from("/host"),
            guest: guest.to_string(),
            access,
        }
    }

    fn report(mounts: &[(&str, bool)]) -> GuestReport {
        GuestReport {
            build: "agent 1".to_string(),
            interfaces: vec![],
            mounts: mounts
                .iter()
                .map(|(path, read_only)| Mount {
                    path: path.to_string(),
                    read_only: *read_only,
                })
                .collect(),
        }
    }

    fn grants() -> Vec<Grant> {
        vec![
            grant("/work", Access::ReadWrite),
            grant("/vendor", Access::ReadOnly),
        ]
    }

    #[test]
    fn a_guest_with_exactly_the_grants_passes() {
        let good = report(&[("/vendor", true), ("/work", false)]);
        assert_eq!(verify_start(&good, &grants(), "agent 1"), Ok(()));
        assert_eq!(verify_start(&report(&[]), &[], "agent 1"), Ok(()));
    }

    #[test]
    fn each_thing_that_is_wrong_has_its_own_failure() {
        let good = report(&[("/vendor", true), ("/work", false)]);
        let fails = |report: &GuestReport| verify_start(report, &grants(), "agent 1").unwrap_err();

        let mut networked = good.clone();
        networked.interfaces = vec!["eth0".into()];
        assert_eq!(
            fails(&networked),
            StartCheckFailure::NetworkInterface("eth0".into())
        );

        let mut extra = good.clone();
        extra.mounts.push(Mount {
            path: "/home".into(),
            read_only: false,
        });
        assert_eq!(
            fails(&extra),
            StartCheckFailure::UnexpectedMount("/home".into())
        );

        assert_eq!(
            fails(&report(&[("/work", false)])),
            StartCheckFailure::MissingMount("/vendor".into())
        );

        let writable = report(&[("/vendor", false), ("/work", false)]);
        assert_eq!(
            fails(&writable),
            StartCheckFailure::WrongAccess("/vendor".into())
        );
        let locked = report(&[("/vendor", true), ("/work", true)]);
        assert_eq!(
            fails(&locked),
            StartCheckFailure::WrongAccess("/work".into())
        );

        let mut other = good;
        other.build = "agent 2".into();
        assert_eq!(
            fails(&other),
            StartCheckFailure::AgentBuild {
                found: "agent 2".into()
            }
        );
    }

    #[test]
    fn an_agent_of_another_build_is_reported_before_the_mounts_it_did_not_make() {
        let mut old = report(&[]);
        old.build = "agent 0".into();
        assert_eq!(
            verify_start(&old, &grants(), "agent 1"),
            Err(StartCheckFailure::AgentBuild {
                found: "agent 0".into()
            })
        );
    }

    #[test]
    fn a_guest_with_a_network_interface_is_refused_before_its_mounts_are_read() {
        let mut bad = report(&[("/nowhere", false)]);
        bad.interfaces = vec!["eth0".into()];
        assert!(matches!(
            verify_start(&bad, &[], "agent 1"),
            Err(StartCheckFailure::NetworkInterface(_))
        ));
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counter() -> (Arc<AtomicUsize>, impl FnOnce() + Send + 'static) {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        (calls, move || {
            seen.fetch_add(1, Ordering::SeqCst);
        })
    }

    #[test]
    fn a_command_past_its_limit_is_stopped_once_as_timed_out() {
        let (calls, on_stop) = counter();
        let mut command = GuestCommand::new(["x"]);
        command.timeout = Some(Duration::from_millis(30));
        let watch = CommandWatch::start(&command, on_stop);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(watch.finish(), Some(GuestExit::TimedOut));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_interrupted_command_is_stopped_as_interrupted() {
        let (calls, on_stop) = counter();
        let flag = Arc::new(AtomicBool::new(false));
        let mut command = GuestCommand::new(["x"]);
        command.interrupted = Some(flag.clone());
        let watch = CommandWatch::start(&command, on_stop);
        flag.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(watch.finish(), Some(GuestExit::Interrupted));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_command_that_ends_first_is_not_stopped() {
        let (calls, on_stop) = counter();
        let mut command = GuestCommand::new(["x"]);
        command.timeout = Some(Duration::from_secs(60));
        let watch = CommandWatch::start(&command, on_stop);
        assert_eq!(watch.finish(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[cfg(test)]
mod world_tests {
    use super::*;

    const DIGEST: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    fn world(grants: Vec<Grant>) -> World {
        World {
            image: std::env::temp_dir(),
            root_image: None,
            image_digest: DIGEST.into(),
            grants,
            memory_mib: 256,
            cpus: 1,
            relay: None,
            trust: None,
            ports: vec![],
            proxy_port: crate::DEFAULT_PROXY_PORT,
            overlay: None,
            disks: vec![],
        }
    }

    fn grant(guest: &str) -> Grant {
        Grant {
            host: std::env::temp_dir(),
            guest: guest.to_string(),
            access: Access::ReadWrite,
        }
    }

    fn problem(world: &World) -> PolicyProblem {
        match world.validate() {
            Err(Error::PolicyInvalid(problem)) => problem,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_world_of_existing_folders_and_good_guest_paths_is_valid() {
        assert!(world(vec![
            grant("/work"),
            grant("/a/b-c_d.e"),
            grant("/.cache"),
            grant("/..x")
        ])
        .validate()
        .is_ok());
        assert!(world(vec![]).validate().is_ok());
    }

    #[test]
    fn a_bad_guest_path_is_refused() {
        for path in [
            "work", "/", "", "/a b", "/a:b", "/a,b", "/../x", "/a/../b", "/é", "//x", "/a/",
            "/./x", "/a/.", "/..",
        ] {
            assert_eq!(
                problem(&world(vec![grant(path)])),
                PolicyProblem::GuestPath(path.to_string()),
                "{path:?}"
            );
        }
    }

    #[test]
    fn no_host_port_is_the_proxy_port_and_the_proxy_port_is_not_0() {
        let with = |ports: &[u16], proxy_port: u16| World {
            ports: ports.iter().map(|p| (*p, PathBuf::new())).collect(),
            proxy_port,
            ..world(vec![])
        };
        assert!(with(&[8080], crate::DEFAULT_PROXY_PORT).validate().is_ok());
        assert!(with(&[crate::DEFAULT_PROXY_PORT], 3128).validate().is_ok());
        assert_eq!(
            problem(&with(&[3128], 3128)),
            PolicyProblem::BadPort("3128".to_string())
        );
        assert_eq!(problem(&with(&[], 0)), PolicyProblem::BadProxyPort(0));
    }

    #[test]
    fn a_guest_path_is_used_once() {
        assert_eq!(
            problem(&world(vec![grant("/work"), grant("/work")])),
            PolicyProblem::DuplicateGuestPath("/work".to_string())
        );
    }

    #[test]
    fn a_missing_folder_is_refused() {
        let mut missing = grant("/work");
        missing.host = "/nonexistent/folder".into();
        assert_eq!(
            problem(&world(vec![missing])),
            PolicyProblem::FolderMissing("/nonexistent/folder".into())
        );
        let mut no_image = world(vec![]);
        no_image.image = "/nonexistent/image".into();
        assert_eq!(
            problem(&no_image),
            PolicyProblem::FolderMissing("/nonexistent/image".into())
        );
    }
}

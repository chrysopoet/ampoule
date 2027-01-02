//! Running commands in a sandbox: clone the workspace, make the world's empty root folder, relay,
//! boot over the root image, check; then run commands in a sandbox session, one after another; then
//! stop, record. Every failure after the clone deletes the copies and closes the relay.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::fork::Forks;
use crate::{
    boot_checked, Admission, Adoption, Applied, Changes, Changeset, CheckpointInfo, CloneCommand,
    CloneRun, CloneSource, Cloner, CommandRecord, Decision, Egress, EgressRules, Error, ForkBudget,
    ForkId, ForkRequest, ForkResource, Grant, GrantRecord, Guest, GuestCommand, GuestOutcome,
    GuestReport, IgnoreRules, KeepOutcome, Machine, Receipt, Relay, SwarmAdmission, SwarmWave,
    Usage, WavePacer, Workspace, World,
};

#[cfg(feature = "start-profile")]
thread_local! {
    static BOOT: std::cell::Cell<Option<(std::time::Instant, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

/// Takes the most recent session boot interval on this thread for release profiling.
#[cfg(feature = "start-profile")]
pub fn take_boot_interval() -> Option<(std::time::Instant, std::time::Instant)> {
    BOOT.take()
}

/// The folder a run's workspace is mounted at in the guest, and where its command starts.
pub const WORKSPACE_GUEST_PATH: &str = "/work";
/// Where the guest sees poet-sandbox's own folders, such as a layer's. No grant may be under it.
pub const RESERVED_GUEST_PATH: &str = "/.poet-sandbox";
/// Where the guest sees the caller's folder under a layer, read-only.
const LAYER_LOWER_GUEST_PATH: &str = "/.poet-sandbox/lower";
/// Where the guest sees a layer's own folder, which it writes.
const LAYER_GUEST_PATH: &str = "/.poet-sandbox/layer";

/// The `PATH` of a command, after the `bin` folders of the run's toolchain packs: the
/// image's own.
pub const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// A toolchain pack a run mounts: a read-only disk, mounted at
/// `/toolchains/<tool>`, with its `bins` folders first on `PATH`. The caller has checked the image
/// against its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackMount {
    /// The tool: a name of lowercase letters, digits and `-`.
    pub tool: String,
    /// Its exact version.
    pub version: String,
    /// The digest of the pack, which the lock names.
    pub digest: String,
    /// The image file on the host.
    pub image: PathBuf,
    /// The SHA-256 of the image file: what the guest runs.
    pub image_digest: String,
    /// The folders of the pack, relative to where it is mounted, that go on `PATH`, in order.
    pub bins: Vec<String>,
}

impl PackMount {
    /// Where it is mounted in the guest.
    pub fn guest_path(&self) -> String {
        format!("/toolchains/{}", self.tool)
    }
}

/// The variables every command is given, under its own, so it never waits for input: no
/// pager, no editor, no prompt, and no terminal.
pub const NON_INTERACTIVE: &[(&str, &str)] = &[
    ("CI", "1"),
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("EDITOR", "true"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("TERM", "dumb"),
];

/// The ports of a run, each held by reference.
pub struct Sandbox<'a> {
    cloner: &'a dyn Cloner,
    root_cloner: Option<&'a dyn Cloner>,
    machine: &'a dyn Machine,
    egress: &'a dyn Egress,
    expected_build: String,
}

/// What a run, or a sandbox session, is asked to work in: the folder, the root, the grants and
/// the network. The commands are given to [`Sandbox::run`] or [`Session::exec`].
#[derive(Debug, Clone)]
pub struct Request {
    /// The folder to copy: the run works on a copy, never on this.
    pub source: PathBuf,
    /// Folders of the host the guest sees besides the workspace. None may be at `/work`.
    pub grants: Vec<Grant>,
    /// The network rules.
    pub rules: EgressRules,
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// Paths reviewed even when the project's ignore rules cover them, in their syntax.
    pub review: Vec<String>,
    /// Paths of the project the guest is not shown, in the ignore files' syntax. Besides these, a
    /// folder the ignore rules cover and a build tool tagged as a cache, such as `target/`, is not
    /// shown unless `review` names it.
    pub skip: Vec<String>,
    /// Hide ignored project paths unless reviewed.
    pub skip_ignored: bool,
    /// The toolchain packs the guest mounts.
    pub toolchains: Vec<PackMount>,
    /// The host ports the guest may reach.
    pub ports: Vec<u16>,
    /// The guest's proxy port, [`crate::DEFAULT_PROXY_PORT`] unless the policy sets one.
    pub proxy_port: u16,
    /// The host's Unix sockets the guest may reach, each at a loopback port.
    pub sockets: Vec<crate::HostSocket>,
    /// Whether the session runs a command on a terminal ([`Session::terminal`]).
    pub terminal: bool,
    /// Whether the session's copy must be a layer, as one kept when it ends ([`Run::keep`]) or put
    /// where the caller says.
    pub layer: bool,
    /// The disk image the world's root lies over, read in place, such as potion's userland
    /// pack's. The world's root folder starts empty and takes its changes.
    pub root_image: RootImage,
    /// The seeds the guest sees in its copy, each a disk image at a path the project folder does
    /// not show the guest. Only a new copy that is a layer takes them, and it cannot be kept.
    pub seeds: Vec<Seed>,
}

/// A disk image the guest sees, read only, under its copy at `path`: what it writes there goes to
/// the copy, never to the image. The caller has checked the image against its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seed {
    /// Where it shows, relative to the workspace: names joined by `/`, as [`is_seed_path`] accepts.
    pub path: String,
    /// The image file on the host.
    pub image: PathBuf,
    /// The SHA-256 of the image file, which the receipt records.
    pub digest: String,
}

/// Whether `path` is a seed's path: relative to the workspace, not empty, names joined by `/`, each
/// a name a guest path may have ([`crate::is_guest_path`]), none `.` or `..`.
pub fn is_seed_path(path: &str) -> bool {
    !path.is_empty() && crate::is_guest_path(&format!("/{path}"))
}

/// Whether `digest` is a SHA-256 as poet-sandbox writes it: 64 lowercase hexadecimal digits.
pub fn is_sha256(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether the relative path `path` is the seed path `seed`, or lies under it.
fn at_or_under(path: &std::path::Path, seed: &str) -> bool {
    path.starts_with(seed)
}

/// Refuses seeds that cannot be given: a path that is not a seed's path, a digest that is not a
/// SHA-256, two seeds at one path or one under another, and a path at which the project folder
/// shows the guest something ([`Error::SeedPathShown`]). [`Sandbox::open`] runs it; a caller runs
/// it first to refuse a request before it reads any seed's image. It reads no image.
pub fn check_seeds(request: &Request) -> Result<(), Error> {
    let bad = |path: &str| {
        Err(Error::PolicyInvalid(crate::PolicyProblem::BadSeedPath(
            path.to_string(),
        )))
    };
    for (n, seed) in request.seeds.iter().enumerate() {
        if !is_seed_path(&seed.path) {
            return bad(&seed.path);
        }
        if !is_sha256(&seed.digest) {
            return Err(Error::PolicyInvalid(crate::PolicyProblem::BadImageDigest(
                seed.digest.clone(),
            )));
        }
        let nested = request.seeds[..n].iter().any(|other| {
            at_or_under(std::path::Path::new(&seed.path), &other.path)
                || at_or_under(std::path::Path::new(&other.path), &seed.path)
        });
        if nested {
            return bad(&seed.path);
        }
    }
    if request.seeds.is_empty() {
        return Ok(());
    }
    let unseen = crate::Unseen::new(
        &request.source,
        &crate::Hide {
            review: request.review.clone(),
            skip: request.skip.clone(),
            skip_ignored: request.skip_ignored,
        },
    );
    for seed in &request.seeds {
        if shows(&request.source, &unseen, &seed.path) {
            return Err(Error::SeedPathShown {
                path: seed.path.clone(),
            });
        }
    }
    Ok(())
}

/// Whether the folder `source`, as `unseen` says the guest sees it, shows the guest something at
/// the relative path `path`: the path itself, or a part of it that is not a folder. A path that is
/// absent, or under a part the guest is not shown, shows nothing. A part that cannot be read
/// counts as shown, so a doubt refuses the seed.
fn shows(source: &std::path::Path, unseen: &crate::Unseen, path: &str) -> bool {
    let names: Vec<&str> = path.split('/').collect();
    let mut prefix = PathBuf::new();
    for (at, name) in names.iter().enumerate() {
        prefix.push(name);
        let meta = match std::fs::symlink_metadata(source.join(&prefix)) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
            Err(_) => return true,
        };
        let kind = if meta.is_dir() {
            crate::Kind::Directory
        } else if meta.file_type().is_symlink() {
            crate::Kind::Symlink
        } else {
            crate::Kind::File
        };
        if unseen.hides_itself(&prefix, kind) {
            return false;
        }
        if at + 1 == names.len() || kind != crate::Kind::Directory {
            return true;
        }
    }
    true
}

/// Moves out of `changeset` into `ignored` what the seeds account for: every change at or under a
/// seed's path, and a folder added or changed above one that holds no other reviewed change, such
/// as the folders made to hold a seed.
fn set_aside_seeds(
    changeset: Changeset,
    mut ignored: Changeset,
    seeds: &[Seed],
) -> (Changeset, Changeset) {
    if seeds.is_empty() {
        return (changeset, ignored);
    }
    let under_seed = |change: &crate::Change| {
        seeds
            .iter()
            .any(|seed| at_or_under(&change.path, &seed.path))
    };
    let mut kept = Changeset::default();
    let lists = [
        (changeset.added, &mut kept.added, &mut ignored.added),
        (changeset.changed, &mut kept.changed, &mut ignored.changed),
        (changeset.deleted, &mut kept.deleted, &mut ignored.deleted),
    ];
    for (changes, to_kept, to_ignored) in lists {
        for change in changes {
            if under_seed(&change) {
                to_ignored.push(change);
            } else {
                to_kept.push(change);
            }
        }
    }
    let above_seed = |change: &crate::Change| {
        change.kind == crate::Kind::Directory
            && seeds.iter().any(|seed| {
                let seed = std::path::Path::new(&seed.path);
                seed != change.path && seed.starts_with(&change.path)
            })
    };
    // The paths a folder above a seed is kept for: every reviewed change but such folders.
    let others: Vec<PathBuf> = kept
        .added
        .iter()
        .chain(&kept.changed)
        .filter(|change| !above_seed(change))
        .chain(&kept.deleted)
        .map(|change| change.path.clone())
        .collect();
    let holds_other = |folder: &std::path::Path| {
        others
            .iter()
            .any(|path| path != folder && path.starts_with(folder))
    };
    let mut result = Changeset {
        deleted: std::mem::take(&mut kept.deleted),
        ..Changeset::default()
    };
    let lists = [
        (kept.added, &mut result.added, &mut ignored.added),
        (kept.changed, &mut result.changed, &mut ignored.changed),
    ];
    for (changes, to_result, to_ignored) in lists {
        for change in changes {
            if above_seed(&change) && !holds_other(&change.path) {
                to_ignored.push(change);
            } else {
                to_result.push(change);
            }
        }
    }
    (result, ignored)
}

/// A disk image that is a world's root, read in place: its file and the SHA-256 of the file,
/// which the receipt records as the image the guest ran. The caller has checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootImage {
    /// The image file on the host.
    pub image: PathBuf,
    /// The SHA-256 of the image file.
    pub image_digest: String,
}

/// Refuses a request's host sockets that it cannot grant: a port that is 0, the proxy
/// port, a granted host port, or another socket's; a path that is not absolute; a path longer than
/// the system's socket address allows.
fn check_sockets(request: &Request) -> Result<(), Error> {
    let mut seen: Vec<u16> = request.ports.clone();
    for socket in &request.sockets {
        let port = socket.port;
        if port == 0 || port == request.proxy_port || seen.contains(&port) {
            return Err(Error::PolicyInvalid(crate::PolicyProblem::BadPort(
                format!("socket {} at port {port}", socket.path.display()),
            )));
        }
        seen.push(port);
        if !crate::is_absolute_text(&socket.path.to_string_lossy()) {
            return Err(Error::PolicyInvalid(crate::PolicyProblem::BadSocketPath(
                socket.path.display().to_string(),
            )));
        }
        crate::check_socket_path(&socket.path)?;
    }
    Ok(())
}

/// What a run, or a sandbox session, produced. The workspace holds the commands' changes until it
/// is applied or deleted; dropping the run deletes them, unless the copy was kept.
pub struct Run {
    /// The record of the run. Its changeset is what is reviewed.
    pub receipt: Receipt,
    /// The changes left out of the review: the project ignores them and the request's `review` does
    /// not name them. They are never applied.
    pub ignored: Changeset,
    /// The copy the commands ran in, shared with every [`Changes`] handle the session gave.
    pub workspace: Changes,
    /// The memory the world held.
    pub usage: Usage,
}

impl Run {
    /// Writes the reviewed changes, the receipt's changeset, to the caller's folder, as they are
    /// now in the copy, path by path. A path that changed in the caller's folder meanwhile
    /// is refused with [`Error::WorkspaceChanged`] and not written; the others are.
    pub fn apply(&mut self) -> Result<Applied, Error> {
        let pending = self.workspace.list()?.only(&self.receipt.changeset);
        self.workspace.apply(&pending)
    }

    /// Keeps the copy on disk under an id, so a later sandbox session opens on it and its changes
    /// can be applied or discarded by another process.
    pub fn keep(&self) -> Result<crate::KeptId, Error> {
        self.workspace.keep()
    }
}

/// One clone of a swarm, ended ([`Session::swarm`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneEnd {
    /// How the clone's command ended, with both of its streams as standard output.
    pub outcome: GuestOutcome,
    /// The memory the clone held.
    pub usage: Usage,
    /// The clone's own record: the session's grants, rules and start checks, the kept command
    /// with the clone's exit, the source it went on from, and its own changeset.
    pub receipt: Receipt,
}

/// A sandbox session: one guest over one copy, that runs commands one after another until
/// it is finished. Each command sees what the ones before it wrote. Dropping it deletes it: the
/// guest is stopped, the relay closed, and both copies removed.
pub struct Session {
    open: Option<Open>,
    request: Request,
    grants: Vec<GrantRecord>,
    report: GuestReport,
    commands: Vec<CommandRecord>,
    /// The digest of what the guest's root was: the image's, or the root image file's.
    root_digest: String,
    /// The session tree: the sources kept and the forks held.
    forks: Forks,
}

/// What a sandbox session holds while it is open.
struct Open {
    guest: Box<dyn Guest>,
    /// The relay; every world has one.
    relay: Option<Box<dyn Relay>>,
    links: Vec<Box<dyn crate::PortLink>>,
    image: Box<dyn Workspace>,
    workspace: Changes,
}

/// What a closed sandbox session leaves: the relay's decisions, the copy, and the world's usage.
struct Closed {
    decisions: Vec<Decision>,
    workspace: Changes,
    usage: Usage,
}

impl Open {
    /// Stops the guest, closes the relay and removes the image's clone. Returns what is left, or
    /// the first error, with the workspace deleted.
    fn close(self) -> Result<Closed, Error> {
        let Open {
            guest,
            relay,
            links,
            image,
            workspace,
        } = self;
        let stopped = guest.stop();
        for link in links {
            link.close();
        }
        let decisions = relay.map_or(Ok(vec![]), |relay| relay.close());
        // What a command wrote outside its grants goes with the image's clone, whatever happened.
        let removed = image.delete();
        match (stopped, decisions, removed) {
            (Ok(usage), Ok(decisions), Ok(())) => {
                // The guest is stopped, so the copy is no longer written by it.
                workspace.end_session();
                Ok(Closed {
                    decisions,
                    workspace,
                    usage,
                })
            }
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                let _ = workspace.delete();
                Err(error)
            }
        }
    }

    /// Ends everything and removes both copies. Errors are dropped: this is the path of a failure
    /// that is already being reported, or of a sandbox session nobody finished.
    fn delete(self) {
        if let Ok(Closed { workspace, .. }) = self.close() {
            let _ = workspace.delete();
        }
    }
}

/// A command's arguments as a receipt records them: UTF-8, with invalid bytes replaced.
fn argv_text(command: &GuestCommand) -> Vec<String> {
    command
        .argv
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

/// The error of a sandbox session that has ended on a failure: nothing of it is left to use.
fn ended() -> Error {
    Error::GuestLost(std::io::Error::other(
        "the sandbox session ended on an earlier failure",
    ))
}

impl Session {
    /// Runs `command` in the guest, over the copy the commands before it wrote to, and returns how it
    /// ended. A command starts in `/work` unless it names another folder. Its exit, its time limit
    /// and its interruption are outcomes, and the sandbox session goes on. An error ends the sandbox
    /// session: both copies are deleted, and every later call fails with [`Error::GuestLost`].
    pub fn exec(&mut self, command: GuestCommand) -> Result<GuestOutcome, Error> {
        let command = self.prepare(command, true);
        self.record(command, |guest, command| guest.exec(command))
    }

    /// A handle to the session's copy, to list, apply and discard from any thread while a command
    /// runs.
    pub fn changes(&self) -> Result<Changes, Error> {
        self.open
            .as_ref()
            .map(|open| open.workspace.clone())
            .ok_or_else(ended)
    }

    /// Saves a named checkpoint of the session's current workspace layer so a later
    /// [`Session::rewind`] can undo subsequent bash writes.
    pub fn checkpoint(&self, name: &str) -> Result<CheckpointInfo, Error> {
        self.changes()?.checkpoint(name)
    }

    /// Lists every checkpoint saved on the session's workspace layer, in name order.
    pub fn checkpoints(&self) -> Result<Vec<CheckpointInfo>, Error> {
        self.changes()?.checkpoints()
    }

    /// Rewinds the session's workspace layer to the named checkpoint, undoing all filesystem
    /// writes made since it was saved and discarding any speculative forks or warm-world sources
    /// kept before the rewind.
    pub fn rewind(&mut self, name: &str) -> Result<CheckpointInfo, Error> {
        self.check_relay()?;
        let workspace = self.changes()?;
        let info = workspace.rewind(name)?;
        self.forks.discard_all();
        self.forks.invalidate_sources();
        Ok(info)
    }

    /// Runs `command` on a terminal of `rows` and `cols`, as [`Session::exec`] runs one
    /// without: over the same copy, recorded in the receipt, and an error ends the sandbox session.
    /// `events` carries the input and the new sizes. A command on a terminal gets no
    /// non-interactive defaults; its `TERM` is the caller's.
    pub fn terminal(
        &mut self,
        command: GuestCommand,
        rows: u16,
        cols: u16,
        events: std::sync::mpsc::Receiver<crate::TerminalEvent>,
    ) -> Result<GuestOutcome, Error> {
        let command = self.prepare(command, false);
        self.record(command, move |guest, command| {
            guest.terminal(command, rows, cols, events)
        })
    }

    /// The command as the guest runs it: in `/work` unless it names another folder, with the packs'
    /// `bins` folders on `PATH`, and the non-interactive defaults when `non_interactive`. The
    /// command's own variables come last, so they win.
    fn prepare(&self, mut command: GuestCommand, non_interactive: bool) -> GuestCommand {
        if command.dir.is_none() {
            command.dir = Some(WORKSPACE_GUEST_PATH.to_string());
        }
        let own = std::mem::take(&mut command.env);
        let path: Vec<String> = self
            .request
            .toolchains
            .iter()
            .flat_map(|pack| {
                let at = pack.guest_path();
                pack.bins.iter().map(move |bin| format!("{at}/{bin}"))
            })
            .chain([DEFAULT_PATH.to_string()])
            .collect();
        let defaults: &[(&str, &str)] = if non_interactive {
            NON_INTERACTIVE
        } else {
            &[]
        };
        command.env = defaults
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .chain([("PATH".into(), path.join(":").into())])
            .chain(own)
            .collect();
        command
    }

    /// Runs `command` with `run` on the open guest, records how it ended, and ends the sandbox
    /// session on an error.
    fn record(
        &mut self,
        command: GuestCommand,
        run: impl FnOnce(&mut dyn Guest, &GuestCommand) -> Result<GuestOutcome, Error>,
    ) -> Result<GuestOutcome, Error> {
        self.check_relay()?;
        let open = self.open.as_mut().ok_or_else(ended)?;
        let result = run(&mut *open.guest, &command);
        self.check_relay()?;
        match result {
            Ok(outcome) => {
                self.commands.push(CommandRecord {
                    argv: argv_text(&command),
                    exit: outcome.exit,
                });
                Ok(outcome)
            }
            Err(error) => {
                self.forks.discard_all();
                if let Some(open) = self.open.take() {
                    open.delete();
                }
                Err(error)
            }
        }
    }

    fn check_relay(&mut self) -> Result<(), Error> {
        let open = self.open.as_ref().ok_or_else(ended)?;
        if open.relay.as_ref().is_some_and(|relay| relay.available()) {
            return Ok(());
        }
        Err(self.relay_lost())
    }

    fn relay_lost(&mut self) -> Error {
        self.forks.discard_all();
        if let Some(open) = self.open.take() {
            open.delete();
        }
        Error::EgressFailed(std::io::Error::other("relay unavailable"))
    }

    /// Runs `command` as [`Session::exec`] would prepare it, until it waits for its standard
    /// input, and keeps the world there: the source of a swarm's clones ([`Session::swarm`]).
    /// The command's writes fail, so it changes nothing in the copy. A command that ends first is
    /// [`KeepOutcome::Ended`], and the session goes on; so it does when the tier cannot keep the
    /// world ([`Error::TierUnsupported`]). Any other error ends the session.
    pub fn keep(&mut self, command: GuestCommand) -> Result<KeepOutcome, Error> {
        self.keep_mode(command, false)
    }

    /// Like [Session::keep], with a private writable layer for each clone. Its receipt
    /// lists workspace changes since command start. No clone writes back to the session.
    pub fn keep_writable(&mut self, command: GuestCommand) -> Result<KeepOutcome, Error> {
        self.keep_mode(command, true)
    }

    fn keep_mode(&mut self, command: GuestCommand, writable: bool) -> Result<KeepOutcome, Error> {
        self.check_relay()?;
        let command = self.prepare(command, true);
        let open = self.open.as_mut().ok_or_else(ended)?;
        let result = if writable {
            open.guest.keep_writable(&command)
        } else {
            open.guest.keep(&command)
        };
        self.check_relay()?;
        match result {
            Ok(KeepOutcome::Kept(mut source)) => {
                source.command = argv_text(&command);
                self.forks.kept(&source, self.commands.len());
                Ok(KeepOutcome::Kept(source))
            }
            Ok(ended) => Ok(ended),
            Err(error @ Error::TierUnsupported { .. }) => Err(error),
            Err(error) => {
                self.forks.discard_all();
                if let Some(open) = self.open.take() {
                    open.delete();
                }
                Err(error)
            }
        }
    }

    /// A swarm: starts a clone of `source`, which this session kept, for each of `clones`, all at
    /// once, then waits for each, and gives each its outcome, its memory and its own receipt, in
    /// the order given. Each clone is its own world with the session's grants, rules and start
    /// checks. Its changeset belongs to that clone alone. Read-only clones have none.
    /// A clone that fails is its own error, and the others and the session
    /// go on.
    pub fn swarm(
        &mut self,
        source: &CloneSource,
        clones: Vec<CloneCommand>,
    ) -> Result<Vec<Result<CloneEnd, Error>>, Error> {
        self.check_relay()?;
        self.forks.check_source(source, self.commands.len())?;
        self.forks.check_budget(
            source.memory,
            u64::from(self.request.cpus),
            clones.len() as u64,
        )?;
        let mut started = Vec::with_capacity(clones.len());
        for clone in &clones {
            let open = self.open.as_mut().ok_or_else(ended)?;
            if !open.relay.as_ref().is_some_and(|relay| relay.available()) {
                break;
            }
            started.push(open.guest.start_clone(source, clone));
        }
        let incomplete = started.len() != clones.len();
        let ended: Vec<Result<CloneEnd, Error>> = started
            .into_iter()
            .map(|run| {
                let (outcome, usage, changes) = run?.wait_with_changes()?;
                self.forks.ended(&usage);
                Ok(self.clone_end(&source.command, &source.digest, outcome, usage, changes))
            })
            .collect();
        if incomplete {
            return Err(self.relay_lost());
        }
        self.check_relay()?;
        Ok(ended)
    }

    /// Like [`Session::swarm`], pacing clone launches through `wave`: at most
    /// `wave.max_in_flight()` clones run at once, with at least `wave.cooldown()` between a
    /// completion and the next admission. Results are returned in the order `clones` was given,
    /// each with its own changeset and receipt, and [`Session::set_fork_budget`] is checked
    /// against peak concurrent clones rather than total swarm size.
    pub fn swarm_paced(
        &mut self,
        source: &CloneSource,
        clones: Vec<CloneCommand>,
        wave: SwarmWave,
    ) -> Result<Vec<Result<CloneEnd, Error>>, Error> {
        let mut pacer = WavePacer::new(wave);
        self.swarm_with_admission(source, clones, &mut pacer)
    }

    /// Like [`Session::swarm`], admitting each clone through caller-supplied `admission`.
    ///
    /// Keeps `poet-sandbox` decoupled from external schedulers while letting callers compose gates
    /// such as `poet_budget::WaveGate`. When `admission.max_in_flight()` reports a concurrency
    /// cap, [`Session::set_fork_budget`] is checked against `clones.len().min(cap)` (at least 1
    /// when `clones` is non-empty). Results preserve the original order of `clones`.
    pub fn swarm_with_admission<A: SwarmAdmission + ?Sized>(
        &mut self,
        source: &CloneSource,
        clones: Vec<CloneCommand>,
        admission: &mut A,
    ) -> Result<Vec<Result<CloneEnd, Error>>, Error> {
        const COOLDOWN_SLICE: Duration = Duration::from_millis(5);

        self.check_relay()?;
        self.forks.check_source(source, self.commands.len())?;
        let peak = if clones.is_empty() {
            0
        } else {
            admission
                .max_in_flight()
                .map_or(clones.len(), |cap| cap.max(1).min(clones.len()))
        };
        self.forks
            .check_budget(source.memory, u64::from(self.request.cpus), peak as u64)?;
        if clones.is_empty() {
            return Ok(Vec::new());
        }

        let total = clones.len();
        let mut results: Vec<Option<Result<CloneEnd, Error>>> = (0..total).map(|_| None).collect();
        let mut in_flight: VecDeque<(usize, Box<dyn CloneRun>)> = VecDeque::new();
        let mut relay_failed = false;

        let finish_one = |this: &mut Self,
                          admission: &mut A,
                          results: &mut [Option<Result<CloneEnd, Error>>],
                          idx: usize,
                          run: Box<dyn CloneRun>| {
            let ended = run.wait_with_changes().map(|(outcome, usage, changes)| {
                this.forks.ended(&usage);
                this.clone_end(&source.command, &source.digest, outcome, usage, changes)
            });
            admission.finish(Instant::now());
            results[idx] = Some(ended);
        };

        for (idx, clone) in clones.iter().enumerate() {
            loop {
                {
                    let open = self.open.as_ref().ok_or_else(ended)?;
                    if !open.relay.as_ref().is_some_and(|relay| relay.available()) {
                        relay_failed = true;
                        break;
                    }
                }
                match admission.try_admit(Instant::now()) {
                    Admission::Admit => {
                        let open = self.open.as_mut().ok_or_else(ended)?;
                        match open.guest.start_clone(source, clone) {
                            Ok(run) => in_flight.push_back((idx, run)),
                            Err(err) => {
                                admission.finish(Instant::now());
                                results[idx] = Some(Err(err));
                            }
                        }
                        break;
                    }
                    Admission::Full => {
                        if let Some((done_idx, run)) = in_flight.pop_front() {
                            finish_one(self, admission, &mut results, done_idx, run);
                        } else {
                            return Err(Error::ForkBudgetExceeded {
                                resource: ForkResource::Forks,
                                limit: admission.max_in_flight().unwrap_or(0) as u64,
                                wanted: 1,
                            });
                        }
                    }
                    Admission::Cooldown(wait) => {
                        let slice = wait.min(COOLDOWN_SLICE);
                        if !slice.is_zero() {
                            std::thread::sleep(slice);
                        }
                    }
                }
            }
            if relay_failed {
                break;
            }
        }

        while let Some((done_idx, run)) = in_flight.pop_front() {
            finish_one(self, admission, &mut results, done_idx, run);
        }
        if relay_failed {
            return Err(self.relay_lost());
        }
        self.check_relay()?;
        Ok(results
            .into_iter()
            .map(|entry| entry.expect("every clone produced a result"))
            .collect())
    }

    /// A clone's end, with its own receipt: the session's grants, rules and start checks, the
    /// kept `command` with the clone's exit, the kept state's `digest`, and its private changes.
    fn clone_end(
        &self,
        command: &[String],
        digest: &str,
        outcome: GuestOutcome,
        usage: Usage,
        changes: Changeset,
    ) -> CloneEnd {
        let mut receipt = self.receipt(
            vec![],
            changes,
            vec![CommandRecord {
                argv: command.to_vec(),
                exit: outcome.exit,
            }],
        );
        receipt.clone_of = Some(digest.to_string());
        CloneEnd {
            outcome,
            usage,
            receipt,
        }
    }

    /// Forks the session: starts a clone of `source` on the call `request` predicts, and holds it
    /// until [`Session::adopt`] or [`Session::discard`]. The source must be one this session kept
    /// since its last command, or the fork is refused with [`Error::ForkStale`]. A fork is one
    /// level deep: it keeps nothing and cannot be forked. On a clone its writes fail and it has no
    /// network, so a fork changes nothing the session sees, and a fork that is discarded costs
    /// only the processor time it used. A tier's refusal, or a clone that cannot start, is the
    /// fork's own error, and the session goes on. A fork past the session's budget
    /// ([`Session::set_fork_budget`]) is refused with [`Error::ForkBudgetExceeded`].
    pub fn fork(&mut self, source: &CloneSource, request: ForkRequest) -> Result<ForkId, Error> {
        self.check_relay()?;
        let open = self.open.as_mut().ok_or_else(ended)?;
        self.forks.start(
            &mut *open.guest,
            source,
            request,
            self.commands.len(),
            u64::from(self.request.cpus),
        )
    }

    /// Sets the most the session's forks may hold at once, checked at each later
    /// [`Session::fork`]. The forks held are not stopped; `discard(&[])` waits for the forks that
    /// missed, which count until then.
    pub fn set_fork_budget(&mut self, budget: ForkBudget) {
        self.forks.set_budget(budget);
    }

    /// Adopts the fork `id` for the real `call`. When `call` is the fork's predicted call, byte
    /// for byte, and no command ran in the session since the fork's source was kept, it waits for
    /// the fork and gives its outcome, memory and own receipt, as [`Session::swarm`] gives a
    /// clone's. Otherwise the fork is told to stop and [`Adoption::Missed`] says why, at once: the
    /// caller runs the call itself, and the session waits for the stopped fork at the next
    /// [`Session::discard`] or at its end. Either way the session no longer holds the fork.
    /// Adopting changes nothing in the session, so other forks of the same source stay adoptable.
    /// A clone that fails is this call's error, and the session goes on.
    pub fn adopt(&mut self, id: ForkId, call: &[u8]) -> Result<Adoption, Error> {
        self.check_relay()?;
        let held = match self.forks.adopt(id, call, self.commands.len())? {
            Ok(held) => held,
            Err(miss) => return Ok(Adoption::Missed(miss)),
        };
        let (command, digest) = (held.command.clone(), held.digest.clone());
        let (outcome, usage, changes) = held.wait()?;
        self.check_relay()?;
        self.forks.ended(&usage);
        Ok(Adoption::Matched(Box::new(
            self.clone_end(&command, &digest, outcome, usage, changes),
        )))
    }

    /// Discards the forks `ids`: every one is told to stop before any is waited for, so they stop
    /// together, and nothing of them is given. An id this session does not hold, or one named
    /// twice, is refused with [`Error::ForkUnknown`], and no fork is stopped.
    pub fn discard(&mut self, ids: &[ForkId]) -> Result<(), Error> {
        self.forks.discard(ids)
    }

    /// The forks the session holds, in the order they were started.
    pub fn forks(&self) -> Vec<ForkId> {
        self.forks.ids()
    }

    /// A receipt of this session's request, grants and start checks, with these decisions,
    /// changes and commands.
    fn receipt(
        &self,
        decisions: Vec<Decision>,
        changeset: Changeset,
        commands: Vec<CommandRecord>,
    ) -> Receipt {
        let request = &self.request;
        let mut receipt = Receipt::new(
            self.root_digest.clone(),
            self.grants.clone(),
            &request.rules,
            decisions,
            changeset,
            &self.report,
            commands,
        );
        receipt.ports = request.ports.clone();
        receipt.sockets = request.sockets.clone();
        receipt.toolchains = request
            .toolchains
            .iter()
            .map(|pack| crate::ToolchainRecord {
                tool: pack.tool.clone(),
                version: pack.version.clone(),
                digest: pack.digest.clone(),
                image_digest: pack.image_digest.clone(),
            })
            .collect();
        receipt.seeds = request
            .seeds
            .iter()
            .map(|seed| crate::SeedRecord {
                path: seed.path.clone(),
                digest: seed.digest.clone(),
            })
            .collect();
        receipt
    }

    /// The relay's decisions so far, in order.
    pub fn decisions(&self) -> Vec<Decision> {
        self.open
            .as_ref()
            .and_then(|open| open.relay.as_ref().map(|relay| relay.decisions()))
            .unwrap_or_default()
    }

    /// Ends the sandbox session: stops the guest, closes the relay, removes the image's clone, and
    /// returns one receipt for every command and the workspace to apply or delete.
    pub fn finish(mut self) -> Result<Run, Error> {
        self.check_relay()?;
        // A fork's clone runs from the guest's kept state, so the forks stop first.
        self.forks.discard_all();
        let open = self.open.take().ok_or_else(ended)?;
        let Closed {
            decisions,
            workspace,
            usage,
        } = open.close()?;
        let listed = workspace
            .list()
            .and_then(|pending| Ok((pending.changeset, workspace.ignore_files()?)));
        let (changes, ignore_files) = match listed {
            Ok(listed) => listed,
            Err(error) => {
                let _ = workspace.delete();
                return Err(error);
            }
        };
        let request = &self.request;
        // The rules are the project's as the copy was made, so a command cannot hide its changes.
        let rules = IgnoreRules::new(&ignore_files, &request.review);
        let (changeset, ignored) = rules.split(changes);
        let (changeset, ignored) = set_aside_seeds(changeset, ignored, &request.seeds);
        let commands = std::mem::take(&mut self.commands);
        let mut receipt = self.receipt(decisions, changeset, commands);
        receipt.ignored = crate::IgnoredCount::of(&ignored);
        let log = workspace.log();
        receipt.applied = log.applied;
        receipt.discarded = log.discarded;
        Ok(Run {
            receipt,
            ignored,
            workspace,
            usage,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.forks.discard_all();
        if let Some(open) = self.open.take() {
            open.delete();
        }
    }
}

impl<'a> Sandbox<'a> {
    /// A sandbox over these ports. `machine` boots each world over its root image; `expected_build`
    /// is the build the start checks accept from its guests.
    pub fn new(
        cloner: &'a dyn Cloner,
        machine: &'a dyn Machine,
        egress: &'a dyn Egress,
        expected_build: impl Into<String>,
    ) -> Sandbox<'a> {
        Sandbox {
            cloner,
            root_cloner: None,
            machine,
            egress,
            expected_build: expected_build.into(),
        }
    }

    /// This sandbox, making the world's empty root folder with `root_cloner` and the caller's
    /// folder with the cloner it was made with, which may be a layer's. Without it, both are the
    /// same.
    pub fn with_root_cloner(mut self, root_cloner: &'a dyn Cloner) -> Sandbox<'a> {
        self.root_cloner = Some(root_cloner);
        self
    }

    /// A root folder that starts empty, for the world whose root is an image: a clone, by the
    /// root's cloner, of an empty folder made for it and removed at once.
    fn empty_root(&self) -> Result<Box<dyn Workspace>, Error> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let empty = std::env::temp_dir().join(format!(
            "poet-sandbox-empty-root-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&empty).map_err(Error::WorkspaceCloneFailed)?;
        let cloned = self
            .root_cloner
            .unwrap_or(self.cloner)
            .clone_workspace(&empty);
        let _ = std::fs::remove_dir(&empty);
        cloned
    }

    /// Opens a sandbox session: clones the request's folder, makes the world's root folder, opens
    /// a relay, and boots and checks a guest. On any failure nothing is left behind.
    pub fn open(&self, request: Request) -> Result<Session, Error> {
        self.open_with(request, |request, cloner| {
            cloner.clone_workspace(&request.source)
        })
    }

    /// Opens a sandbox session on the kept copy `id` of `kept` in place of a new clone.
    /// The request's source must be the copy's source, or it is refused as
    /// [`crate::PolicyProblem::KeptSourceDiffers`]. A session already open on the copy refuses it
    /// with [`Error::KeptCopyBusy`]. The copy is opened as it was left: nothing of the project
    /// folder is taken in. On a failure the kept copy stays as it was.
    pub fn open_kept(
        &self,
        kept: &dyn crate::KeptCopies,
        id: &crate::KeptId,
        request: Request,
    ) -> Result<Session, Error> {
        // A kept copy was never seeded, and a seed is given only to a new one.
        if !request.seeds.is_empty() {
            return Err(Error::PolicyInvalid(crate::PolicyProblem::SeedWithKeptCopy));
        }
        let info = kept.info(id)?;
        if info.source != request.source {
            return Err(Error::PolicyInvalid(
                crate::PolicyProblem::KeptSourceDiffers(request.source.clone()),
            ));
        }
        self.open_with(request, |_, _| kept.open_for_session(id))
    }

    /// Opens a session of `request` with the workspace that `workspace` makes with the sandbox's
    /// cloner.
    fn open_with(
        &self,
        request: Request,
        workspace: impl FnOnce(&Request, &dyn Cloner) -> Result<Box<dyn Workspace>, Error>,
    ) -> Result<Session, Error> {
        if let Some(grant) = request.grants.iter().find(|grant| {
            grant.guest == WORKSPACE_GUEST_PATH
                || grant.guest == RESERVED_GUEST_PATH
                || grant.guest.starts_with(&format!("{RESERVED_GUEST_PATH}/"))
        }) {
            return Err(Error::PolicyInvalid(
                crate::PolicyProblem::DuplicateGuestPath(grant.guest.clone()),
            ));
        }
        check_sockets(&request)?;
        check_seeds(&request)?;
        let machine = self.machine;
        let expected_build = &self.expected_build;
        let cloner = self.cloner;
        // Every grant is a share: the machine packs a grant's folder into its world's image itself.
        let mut records: Vec<GrantRecord> = request
            .grants
            .iter()
            .map(|grant| GrantRecord {
                host: grant.host.clone(),
                guest: grant.guest.clone(),
                access: grant.access,
            })
            .collect();
        let workspace = workspace(&request, cloner)?;
        // A seed lies under a layer's upper folder, so a copy of its own cannot take one.
        if !request.seeds.is_empty() && workspace.layer().is_none() {
            let _ = workspace.delete();
            return Err(Error::PolicyInvalid(crate::PolicyProblem::SeedWithoutLayer));
        }
        let root_image = request.root_image.clone();
        let image = match self.empty_root() {
            Ok(image) => image,
            Err(error) => {
                let _ = workspace.delete();
                return Err(error);
            }
        };
        // Every world gets the relay, so a refused host is a decision in the receipt.
        let relay = match self.egress.open(&request.rules) {
            Ok(relay) => Some(relay),
            Err(error) => {
                let _ = image.delete();
                let _ = workspace.delete();
                return Err(error);
            }
        };
        let close_relay = |relay: Option<Box<dyn Relay>>| {
            if let Some(relay) = relay {
                let _ = relay.close();
            }
        };
        let mut links: Vec<Box<dyn crate::PortLink>> = vec![];
        let opened = request
            .ports
            .iter()
            .map(|port| self.egress.open_port(*port))
            .chain(
                request
                    .sockets
                    .iter()
                    .map(|socket| self.egress.open_socket(&socket.path)),
            );
        for link in opened {
            match link {
                Ok(link) => links.push(link),
                Err(error) => {
                    for link in links {
                        link.close();
                    }
                    close_relay(relay);
                    let _ = image.delete();
                    let _ = workspace.delete();
                    return Err(error);
                }
            }
        }
        // A layer is two shares, the caller's folder read-only and the layer's own folder, with an
        // overlay of them at /work; a folder of its own is one share at /work.
        let (workspace_grants, overlay) = match workspace.layer() {
            Some(layer) => (
                vec![
                    Grant {
                        host: layer.lower.clone(),
                        guest: LAYER_LOWER_GUEST_PATH.to_string(),
                        access: crate::Access::ReadOnly,
                    },
                    Grant {
                        host: layer.dir.clone(),
                        guest: LAYER_GUEST_PATH.to_string(),
                        access: crate::Access::ReadWrite,
                    },
                ],
                Some(crate::Overlay {
                    target: WORKSPACE_GUEST_PATH.to_string(),
                    lower: LAYER_LOWER_GUEST_PATH.to_string(),
                    upper: format!("{LAYER_GUEST_PATH}/{}", crate::LAYER_UPPER),
                    work: format!("{LAYER_GUEST_PATH}/{}", crate::LAYER_WORK),
                    hide: crate::Hide {
                        review: request.review.clone(),
                        skip: request.skip.clone(),
                        skip_ignored: request.skip_ignored,
                    },
                    seeds: request
                        .seeds
                        .iter()
                        .map(|seed| crate::OverlaySeed {
                            path: seed.path.clone(),
                            image: seed.image.clone(),
                        })
                        .collect(),
                }),
            ),
            None => (
                vec![Grant {
                    host: workspace.root().to_path_buf(),
                    guest: WORKSPACE_GUEST_PATH.to_string(),
                    access: crate::Access::ReadWrite,
                }],
                None,
            ),
        };
        for (n, grant) in workspace_grants.iter().enumerate() {
            records.insert(
                n,
                GrantRecord {
                    host: grant.host.clone(),
                    guest: grant.guest.clone(),
                    access: grant.access,
                },
            );
        }
        let mut grants = workspace_grants;
        grants.extend(request.grants.iter().cloned());
        // Each pack is a read-only disk, which the start checks see as a mount like any other.
        let disks: Vec<crate::Disk> = request
            .toolchains
            .iter()
            .map(|pack| crate::Disk::of(pack.image.clone(), pack.guest_path()))
            .collect();
        let root_digest = root_image.image_digest.clone();
        let world = World {
            image: image.root().to_path_buf(),
            root_image: Some(root_image.image),
            image_digest: root_digest.clone(),
            grants,
            disks,
            memory_mib: request.memory_mib,
            cpus: request.cpus,
            relay: relay.as_ref().map(|relay| relay.address().to_path_buf()),
            trust: relay.as_ref().and_then(|relay| relay.trust_anchor()),
            ports: request
                .ports
                .iter()
                .copied()
                .chain(request.sockets.iter().map(|socket| socket.port))
                .zip(&links)
                .map(|(port, link)| (port, link.address().to_path_buf()))
                .collect(),
            proxy_port: request.proxy_port,
            overlay,
        };
        let seed_paths: Vec<String> = request.seeds.iter().map(|s| s.path.clone()).collect();
        #[cfg(feature = "start-profile")]
        let before = std::time::Instant::now();
        let boot = boot_checked(machine, &world, expected_build);
        #[cfg(feature = "start-profile")]
        BOOT.set(Some((before, std::time::Instant::now())));
        match boot {
            Ok((guest, report)) => Ok(Session {
                open: Some(Open {
                    guest,
                    relay,
                    links,
                    image,
                    workspace: Changes::new(workspace).with_seeds(seed_paths),
                }),
                request,
                grants: records,
                report,
                commands: vec![],
                root_digest,
                forks: Forks::default(),
            }),
            Err(error) => {
                for link in links {
                    link.close();
                }
                close_relay(relay);
                let _ = image.delete();
                let _ = workspace.delete();
                Err(error)
            }
        }
    }

    /// Runs one command: [`Sandbox::open`], one [`Session::exec`], [`Session::finish`]. Returns how
    /// the command ended and the run, or the error of the step that failed, with nothing left behind.
    pub fn run(
        &self,
        request: Request,
        command: GuestCommand,
    ) -> Result<(GuestOutcome, Run), Error> {
        let mut session = self.open(request)?;
        let outcome = session.exec(command)?;
        let run = session.finish()?;
        Ok((outcome, run))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, ErrorCode, PolicyProblem};

    fn request(source: &std::path::Path, seeds: &[&str]) -> Request {
        Request {
            source: source.to_path_buf(),
            grants: vec![],
            rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
            memory_mib: 256,
            cpus: 1,
            review: vec![],
            skip: vec![],
            skip_ignored: false,
            toolchains: vec![],
            ports: vec![],
            proxy_port: crate::DEFAULT_PROXY_PORT,
            sockets: vec![],
            root_image: RootImage {
                image: PathBuf::from("/root.img"),
                image_digest: "ab".repeat(32),
            },
            terminal: false,
            layer: true,
            seeds: seeds
                .iter()
                .map(|path| Seed {
                    path: path.to_string(),
                    digest: "cd".repeat(32),
                    image: PathBuf::new(),
                })
                .collect(),
        }
    }

    fn code(request: &Request) -> Option<ErrorCode> {
        check_seeds(request).err().map(|error| error.code())
    }

    /// A seed at a path the project folder shows the guest is refused, whether the path is there
    /// or a part above it is a file; a path that is absent, or that the guest is not shown, takes
    /// one.
    #[test]
    fn a_seed_at_a_path_the_guest_is_shown_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
        std::fs::write(dir.path().join("notes.txt"), "a file").unwrap();
        for shown in ["target", "target/debug", "notes.txt", "notes.txt/below"] {
            assert_eq!(
                code(&request(dir.path(), &[shown])),
                Some(ErrorCode::SeedPathShown),
                "{shown}"
            );
        }
        for absent in ["node_modules", "target/release", "a/b/c"] {
            assert_eq!(code(&request(dir.path(), &[absent])), None, "{absent}");
        }
        let mut hidden = request(dir.path(), &["target", "target2/x"]);
        hidden.skip = vec!["target".to_string()];
        assert_eq!(code(&hidden), None, "a path the guest is never shown");
    }

    /// A path that is not a seed's, two seeds at one path or one under another, and a digest that
    /// is not a SHA-256 are refused before the project folder is read.
    #[test]
    fn a_seed_that_cannot_be_given_is_refused_as_a_bad_policy() {
        let dir = tempfile::tempdir().unwrap();
        for seeds in [
            &["/abs"][..],
            &["../up"],
            &["a/../b"],
            &[""],
            &["a//b"],
            &["a", "a"],
            &["a", "a/b"],
            &["a/b", "a"],
        ] {
            let error = check_seeds(&request(dir.path(), seeds)).unwrap_err();
            assert!(
                matches!(error, Error::PolicyInvalid(PolicyProblem::BadSeedPath(_))),
                "{seeds:?}: {error:?}"
            );
        }
        let mut bad = request(dir.path(), &["a"]);
        bad.seeds[0].digest = "AB".repeat(32);
        assert!(matches!(
            check_seeds(&bad),
            Err(Error::PolicyInvalid(PolicyProblem::BadImageDigest(_)))
        ));
    }

    /// A change at or under a seed's path, and a folder made only to hold one, are set aside; a
    /// change beside a seed, or a folder that holds another change, stays to review.
    #[test]
    fn a_change_at_a_seed_is_set_aside_and_one_beside_it_is_kept() {
        let seeds = [Seed {
            path: "web/node_modules".to_string(),
            digest: "cd".repeat(32),
            image: PathBuf::new(),
        }];
        let changeset = Changeset {
            added: vec![
                Change::directory("web"),
                Change::directory("web/node_modules"),
                Change::file("web/node_modules/new.js"),
            ],
            changed: vec![Change::file("web/node_modules/left/index.js")],
            deleted: vec![Change::file("web/node_modules/gone.js")],
        };
        let (kept, ignored) = set_aside_seeds(changeset, Changeset::default(), &seeds);
        assert_eq!(kept, Changeset::default());
        assert_eq!(ignored.added.len(), 3);
        assert_eq!(ignored.changed.len(), 1);
        assert_eq!(ignored.deleted.len(), 1);

        let changeset = Changeset {
            added: vec![
                Change::directory("web"),
                Change::file("web/app.js"),
                Change::file("web/node_modules/new.js"),
            ],
            ..Changeset::default()
        };
        let (kept, ignored) = set_aside_seeds(changeset, Changeset::default(), &seeds);
        assert_eq!(
            kept.added,
            [Change::directory("web"), Change::file("web/app.js")]
        );
        assert_eq!(ignored.added, [Change::file("web/node_modules/new.js")]);
    }
}

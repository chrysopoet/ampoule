//! Running commands in a sandbox: clone the workspace and
//! the image, check the image, relay, boot, check; then run commands in a sandbox session, one after
//! another; then stop, record. Every failure after the clone deletes the copies and closes the
//! relay.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::{
    boot_checked, Applied, Changes, Changeset, CloneCommand, CloneSource, Cloner, CommandRecord,
    Decision, DiskWriter, Egress, EgressRules, Error, Grant, GrantRecord, GrantTransport, Guest,
    GuestCommand, GuestOutcome, GuestReport, IgnoreRules, Images, KeepOutcome, Machine, Receipt,
    Relay, Tier, TierChoice, Usage, Workspace, World,
};

/// The folder a run's workspace is mounted at in the guest, and where its command starts.
pub const WORKSPACE_GUEST_PATH: &str = "/work";
/// Where the guest sees ampoule's own folders, such as a layer's. No grant may be under it.
pub const RESERVED_GUEST_PATH: &str = "/.ampoule";
/// Where the guest sees the caller's folder under a layer, read-only.
const LAYER_LOWER_GUEST_PATH: &str = "/.ampoule/lower";
/// Where the guest sees a layer's own folder, which it writes.
const LAYER_GUEST_PATH: &str = "/.ampoule/layer";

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
    image_cloner: Option<&'a dyn Cloner>,
    machine: &'a dyn Machine,
    egress: &'a dyn Egress,
    images: &'a dyn Images,
    expected_build: String,
    disks: Option<(&'a dyn DiskWriter, PathBuf)>,
    belljar: Option<crate::BelljarPorts<'a>>,
    /// The flag an interruption sets; a disk image being written stops when it is set.
    interrupted: Arc<AtomicBool>,
}

/// The disks a run wrote for its read-only grants, by image; each sidecar goes with its image. They
/// are removed when this is dropped, so a run that ends, fails or is dropped leaves none behind.
#[derive(Default)]
struct TempImages(Vec<PathBuf>);

impl Drop for TempImages {
    fn drop(&mut self) {
        for image in &self.0 {
            let _ = std::fs::remove_file(image);
            let _ = std::fs::remove_file(crate::sidecar_path(image));
        }
    }
}

/// What a run, or a sandbox session, is asked to work in: the folder, the image, the grants and
/// the network. The commands are given to [`Sandbox::run`] or [`Session::exec`].
#[derive(Debug, Clone)]
pub struct Request {
    /// The folder to copy: the run works on a copy, never on this.
    pub source: PathBuf,
    /// The folder of the guest's image. A run boots a clone of it, never the folder itself.
    pub image: PathBuf,
    /// The image's digest. A run boots nothing when its clone has another.
    pub image_digest: String,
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
    /// The toolchain packs the guest mounts.
    pub toolchains: Vec<PackMount>,
    /// The host ports the guest may reach.
    pub ports: Vec<u16>,
    /// The guest's proxy port, [`crate::DEFAULT_PROXY_PORT`] unless the policy sets one.
    pub proxy_port: u16,
    /// The host's Unix sockets the guest may reach, each at a loopback port.
    pub sockets: Vec<crate::HostSocket>,
    /// The tier the session runs on, or [`TierChoice::Auto`] for the core's choice
    /// ([`crate::choose_tier`]).
    pub tier: TierChoice,
    /// Whether the session runs a command on a terminal ([`Session::terminal`]).
    pub terminal: bool,
    /// Whether the session's copy must be a layer, as one kept when it ends ([`Run::keep`]) or put
    /// where the caller says.
    pub layer: bool,
    /// The carboy image a world's root lies over on a tier that reads one in place (the belljar
    /// tier), such as a userland pack's: such a world boots no clone of [`Request::image`], and
    /// its root folder starts empty and takes its changes. `None`, or the microVM: the image's
    /// clone is the root.
    pub root_image: Option<RootImage>,
}

/// A carboy image that is a world's root, read in place: its file and the SHA-256 of the file,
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
}

/// What a sandbox session holds while it is open.
struct Open {
    guest: Box<dyn Guest>,
    /// The relay, on a tier with a network; the belljar tier has none.
    relay: Option<Box<dyn Relay>>,
    links: Vec<Box<dyn crate::PortLink>>,
    image: Box<dyn Workspace>,
    workspace: Changes,
    /// The grants' images, removed after the guest is stopped.
    grant_images: TempImages,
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
            grant_images,
        } = self;
        let stopped = guest.stop();
        // The guest is stopped, so nothing reads the images any more.
        drop(grant_images);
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
        let open = self.open.as_mut().ok_or_else(ended)?;
        match run(&mut *open.guest, &command) {
            Ok(outcome) => {
                self.commands.push(CommandRecord {
                    argv: argv_text(&command),
                    exit: outcome.exit,
                });
                Ok(outcome)
            }
            Err(error) => {
                if let Some(open) = self.open.take() {
                    open.delete();
                }
                Err(error)
            }
        }
    }

    /// Runs `command` as [`Session::exec`] would prepare it, until it waits for its standard
    /// input, and keeps the world there: the source of a swarm's clones ([`Session::swarm`]).
    /// The command's writes fail, so it changes nothing in the copy. A command that ends first is
    /// [`KeepOutcome::Ended`], and the session goes on; so it does when the tier cannot keep the
    /// world ([`Error::TierUnsupported`]). Any other error ends the session.
    pub fn keep(&mut self, command: GuestCommand) -> Result<KeepOutcome, Error> {
        let command = self.prepare(command, true);
        let open = self.open.as_mut().ok_or_else(ended)?;
        match open.guest.keep(&command) {
            Ok(KeepOutcome::Kept(mut source)) => {
                source.command = argv_text(&command);
                Ok(KeepOutcome::Kept(source))
            }
            Ok(ended) => Ok(ended),
            Err(error @ Error::TierUnsupported { .. }) => Err(error),
            Err(error) => {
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
    /// checks; what it wrote would be its own changeset, never the session's, and is empty while
    /// a clone's writes fail. A clone that fails is its own error, and the others and the session
    /// go on.
    pub fn swarm(
        &mut self,
        source: &CloneSource,
        clones: Vec<CloneCommand>,
    ) -> Result<Vec<Result<CloneEnd, Error>>, Error> {
        let open = self.open.as_mut().ok_or_else(ended)?;
        let started: Vec<_> = clones
            .iter()
            .map(|clone| open.guest.start_clone(source, clone))
            .collect();
        let ended: Vec<Result<CloneEnd, Error>> = started
            .into_iter()
            .map(|run| {
                let (outcome, usage) = run?.wait()?;
                let mut receipt = self.receipt(
                    vec![],
                    Changeset::default(),
                    vec![CommandRecord {
                        argv: source.command.clone(),
                        exit: outcome.exit,
                    }],
                );
                receipt.clone_of = Some(source.digest.clone());
                Ok(CloneEnd {
                    outcome,
                    usage,
                    receipt,
                })
            })
            .collect();
        Ok(ended)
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
        if let Some(open) = self.open.take() {
            open.delete();
        }
    }
}

impl<'a> Sandbox<'a> {
    /// A sandbox over these ports. `expected_build` is the agent build the start checks accept.
    pub fn new(
        cloner: &'a dyn Cloner,
        machine: &'a dyn Machine,
        egress: &'a dyn Egress,
        images: &'a dyn Images,
        expected_build: impl Into<String>,
    ) -> Sandbox<'a> {
        Sandbox {
            cloner,
            image_cloner: None,
            machine,
            egress,
            images,
            expected_build: expected_build.into(),
            disks: None,
            belljar: None,
            interrupted: Arc::new(AtomicBool::new(false)),
        }
    }

    /// This sandbox, also able to run a session on the belljar tier (ADR kk9u), with its ports. A
    /// request's [`TierChoice`] decides which tier a session runs on ([`crate::choose_tier`]).
    pub fn with_belljar(mut self, ports: crate::BelljarPorts<'a>) -> Sandbox<'a> {
        self.belljar = Some(ports);
        self
    }

    /// This sandbox, cloning the guest's image with `image_cloner` and the caller's folder with the
    /// cloner it was made with, which may be a layer's. Without it, both are the same.
    pub fn with_image_cloner(mut self, image_cloner: &'a dyn Cloner) -> Sandbox<'a> {
        self.image_cloner = Some(image_cloner);
        self
    }

    /// This sandbox, giving a read-only grant of many small files as a disk: `writer`
    /// measures a grant's folder and, when [`crate::FolderStats::prefers_disk`] says so, writes it as
    /// an image in `scratch`, a folder only the user can read, which the run empties as it ends. A
    /// sandbox without this gives every grant as a share.
    pub fn with_disks(
        mut self,
        writer: &'a dyn DiskWriter,
        scratch: impl Into<PathBuf>,
    ) -> Sandbox<'a> {
        self.disks = Some((writer, scratch.into()));
        self
    }

    /// This sandbox, stopping a disk image's write when `interrupted` is set: the write
    /// returns [`Error::Interrupted`]. Without it, nothing is interrupted.
    pub fn with_interrupt(mut self, interrupted: Arc<AtomicBool>) -> Sandbox<'a> {
        self.interrupted = interrupted;
        self
    }

    /// The request's grants as the guest gets them: each read-only grant whose folder
    /// prefers a disk is written as an image, and the others stay shares. Returns the shares, the
    /// disks, the record of each grant for the receipt, and the images to remove.
    #[allow(clippy::type_complexity)]
    fn give_grants(
        &self,
        request: &Request,
        tier: Tier,
    ) -> Result<(Vec<Grant>, Vec<crate::Disk>, Vec<GrantRecord>, TempImages), Error> {
        // The belljar tier packs a grant's folder into its world's image itself, so a disk
        // written first would only be read again.
        let writer = match tier {
            Tier::MicroVm => self.disks.as_ref(),
            Tier::Belljar => None,
        };
        let mut shares = vec![];
        let mut disks = vec![];
        let mut records = vec![];
        let mut images = TempImages::default();
        let record = |grant: &Grant, transport, image_digest, skipped| GrantRecord {
            host: grant.host.clone(),
            guest: grant.guest.clone(),
            access: grant.access,
            transport,
            image_digest,
            skipped,
        };
        for (n, grant) in request.grants.iter().enumerate() {
            if let (crate::Access::ReadOnly, Some((writer, scratch))) = (grant.access, writer) {
                if writer.measure(&grant.host)?.prefers_disk() {
                    let image = scratch.join(format!("grant-{}-{n}.img", std::process::id()));
                    // The image is the guest's from here on: it is removed whatever happens next.
                    images.0.push(image.clone());
                    let written = writer
                        .write(&grant.host, &image, &self.interrupted)
                        .map_err(|error| match error {
                            Error::GrantEntryUnsupported { entry, .. } => {
                                Error::GrantEntryUnsupported {
                                    grant: grant.guest.clone(),
                                    entry,
                                }
                            }
                            other => other,
                        })?;
                    records.push(record(
                        grant,
                        GrantTransport::Disk,
                        Some(written.digest),
                        written.skipped,
                    ));
                    disks.push(crate::Disk::of(image, grant.guest.clone()));
                    continue;
                }
            }
            shares.push(grant.clone());
            records.push(record(grant, GrantTransport::Share, None, 0));
        }
        Ok((shares, disks, records, images))
    }

    /// Checks that the request's image has the request's digest, clones it, and checks it again
    ///. The image was the checked one before and after the clone was made, so the
    /// clone holds what was checked. On any failure nothing is left behind.
    fn clone_image(&self, request: &Request) -> Result<Box<dyn Workspace>, Error> {
        self.check_image(request)?;
        let image = self
            .image_cloner
            .unwrap_or(self.cloner)
            .clone_workspace(&request.image)
            .map_err(|error| match error {
                Error::WorkspaceCloneFailed(source) => {
                    Error::WorkspaceCloneFailed(std::io::Error::new(
                        source.kind(),
                        format!("the image {}: {source}", request.image.display()),
                    ))
                }
                other => other,
            })?;
        if let Err(error) = self.check_image(request) {
            let _ = image.delete();
            return Err(error);
        }
        Ok(image)
    }

    /// A root folder that starts empty, for a world whose root is an image: a clone, by the image's
    /// cloner, of an empty folder made for it and removed at once.
    fn empty_root(&self) -> Result<Box<dyn Workspace>, Error> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let empty = std::env::temp_dir().join(format!(
            "ampoule-empty-root-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&empty).map_err(Error::WorkspaceCloneFailed)?;
        let cloned = self
            .image_cloner
            .unwrap_or(self.cloner)
            .clone_workspace(&empty);
        let _ = std::fs::remove_dir(&empty);
        cloned
    }

    /// Refuses an image whose digest is not the request's.
    fn check_image(&self, request: &Request) -> Result<(), Error> {
        let found = self.images.digest(&request.image)?;
        if found != request.image_digest {
            return Err(Error::ImageMismatch {
                expected: request.image_digest.clone(),
                found,
            });
        }
        Ok(())
    }

    /// Opens a sandbox session: clones the request's folder, checks and clones the image,
    /// opens a relay, and boots and checks a guest. On any failure nothing is left behind.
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
        let info = kept.info(id)?;
        if info.source != request.source {
            return Err(Error::PolicyInvalid(
                crate::PolicyProblem::KeptSourceDiffers(request.source.clone()),
            ));
        }
        self.open_with(request, |_, _| kept.open_for_session(id))
    }

    /// Opens a session of `request` on the tier the core chooses, with the workspace that
    /// `workspace` makes with the sandbox's cloner.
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
        // The tier is chosen before anything is copied or started, so a refusal leaves nothing.
        let tier = crate::choose_tier(&request, self.belljar.is_some())?;
        let (machine, expected_build) = match (tier, &self.belljar) {
            (Tier::Belljar, Some(belljar)) => (belljar.machine, &belljar.expected_build),
            _ => (self.machine, &self.expected_build),
        };
        let cloner = self.cloner;
        // The grants come first: an image that cannot be written stops the request before anything is
        // copied or started, and the images are removed on every way out of this function.
        let (shares, grant_disks, mut records, grant_images) = self.give_grants(&request, tier)?;
        let workspace = workspace(&request, cloner)?;
        // A root image is read in place on the belljar tier: the guest image is not needed.
        let root_image = match (tier, &request.root_image) {
            (Tier::Belljar, Some(root)) => Some(root.clone()),
            _ => None,
        };
        let cloned = match &root_image {
            Some(_) => self.empty_root(),
            None => self.clone_image(&request),
        };
        let image = match cloned {
            Ok(image) => image,
            Err(error) => {
                let _ = workspace.delete();
                return Err(error);
            }
        };
        // Every world gets the relay, on either tier, so a refused host is a decision in the receipt
        // wherever the command runs.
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
                    transport: GrantTransport::Share,
                    image_digest: None,
                    skipped: 0,
                },
            );
        }
        let mut grants = workspace_grants;
        grants.extend(shares);
        // Each pack is a read-only disk, which the start checks see as a mount like any other.
        let disks: Vec<crate::Disk> = request
            .toolchains
            .iter()
            .map(|pack| crate::Disk::of(pack.image.clone(), pack.guest_path()))
            .chain(grant_disks)
            .collect();
        let root_digest = match &root_image {
            Some(root) => root.image_digest.clone(),
            None => request.image_digest.clone(),
        };
        let world = World {
            image: image.root().to_path_buf(),
            root_image: root_image.map(|root| root.image),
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
        match boot_checked(machine, &world, expected_build) {
            Ok((guest, report)) => Ok(Session {
                open: Some(Open {
                    guest,
                    relay,
                    links,
                    image,
                    workspace: Changes::new(workspace),
                    grant_images,
                }),
                request,
                grants: records,
                report,
                commands: vec![],
                root_digest,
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

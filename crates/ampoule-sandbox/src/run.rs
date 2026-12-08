//! Running commands in a sandbox (ADR 0005, ADR 0008, ADR 0011, ADR 0024): clone the workspace and
//! the image, check the image, relay, boot, check; then run commands in a sandbox session, one after
//! another; then stop, record. Every failure after the clone discards the copies and closes the
//! relay.

use std::path::PathBuf;

use crate::{
    boot_checked, Applied, Changes, Changeset, Cloner, CommandRecord, Decision, DiskWriter, Egress,
    EgressRules, Error, Grant, GrantRecord, GrantTransport, Guest, GuestCommand, GuestOutcome,
    GuestReport, IgnoreRules, Images, Machine, Receipt, Relay, Usage, Workspace, World,
};

/// The folder a run's workspace is mounted at in the guest, and where its command starts.
pub const WORKSPACE_GUEST_PATH: &str = "/work";

/// The `PATH` of a command, after the `bin` folders of the run's toolchain packs (ADR 0030): the
/// image's own.
pub const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// A toolchain pack a run mounts (ADR 0030, ADR 0043): a read-only disk, mounted at
/// `/toolchains/<tool>`, with its `bin` folder first on `PATH`. The caller has checked the image
/// against its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackMount {
    /// The tool: a name of lowercase letters, digits and `-`.
    pub tool: String,
    /// Its exact version.
    pub version: String,
    /// The digest of its tree, which the catalog and the lock name.
    pub digest: String,
    /// The image file on the host.
    pub image: PathBuf,
    /// The SHA-256 of the image file: what the guest runs.
    pub image_digest: String,
    /// Whether the pack's rows were resolved on this machine and pinned in a lock, and not reviewed
    /// and shipped with the build (ADR 0042). The receipt says which.
    pub resolved: bool,
}

impl PackMount {
    /// Where it is mounted in the guest.
    pub fn guest_path(&self) -> String {
        format!("/toolchains/{}", self.tool)
    }
}

/// The variables every command is given, under its own, so it never waits for input (ADR 0027): no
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
    machine: &'a dyn Machine,
    egress: &'a dyn Egress,
    images: &'a dyn Images,
    expected_build: String,
    disks: Option<(&'a dyn DiskWriter, PathBuf)>,
}

/// The disk images a run wrote for its read-only grants (ADR 0044). They are removed when this is
/// dropped, so a run that ends, fails or is dropped leaves none behind.
#[derive(Default)]
struct TempImages(Vec<PathBuf>);

impl Drop for TempImages {
    fn drop(&mut self) {
        for image in &self.0 {
            let _ = std::fs::remove_file(image);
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
    /// The image's digest (ADR 0011). A run boots nothing when its clone has another.
    pub image_digest: String,
    /// Folders of the host the guest sees besides the workspace. None may be at `/work`.
    pub grants: Vec<Grant>,
    /// The network rules.
    pub rules: EgressRules,
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// Paths reviewed even when the project's ignore rules cover them, in their syntax (ADR 0025).
    pub review: Vec<String>,
    /// The toolchain packs the guest mounts (ADR 0030).
    pub toolchains: Vec<PackMount>,
    /// The host ports the guest may reach (ADR 0034).
    pub ports: Vec<u16>,
    /// The guest's proxy port (ADR 0037), [`crate::DEFAULT_PROXY_PORT`] unless the policy sets one.
    pub proxy_port: u16,
    /// The host's Unix sockets the guest may reach, each at a loopback port (ADR 0054).
    pub sockets: Vec<crate::HostSocket>,
}

/// Refuses a request's host sockets that it cannot grant (ADR 0054): a port that is 0, the proxy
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
        if !socket.path.is_absolute() {
            return Err(Error::PolicyInvalid(crate::PolicyProblem::BadSocketPath(
                socket.path.display().to_string(),
            )));
        }
        crate::check_socket_path(&socket.path)?;
    }
    Ok(())
}

/// What a run, or a sandbox session, produced. The workspace holds the commands' changes until it
/// is applied or discarded; dropping the run discards them, unless the copy was kept (ADR 0053).
pub struct Run {
    /// The record of the run. Its changeset is what is reviewed.
    pub receipt: Receipt,
    /// The changes left out of the review: the project ignores them and the request's `review` does
    /// not name them (ADR 0025). They are never applied.
    pub ignored: Changeset,
    /// The copy the commands ran in, shared with every [`Changes`] handle the session gave.
    pub workspace: Changes,
    /// The memory the world held (ADR 0040).
    pub usage: Usage,
}

impl Run {
    /// Writes the reviewed changes, the receipt's changeset, to the caller's folder, as they are
    /// now in the copy, path by path (ADR 0063). A path that changed in the caller's folder meanwhile
    /// is refused with [`Error::WorkspaceChanged`] and not written; the others are.
    pub fn apply(&mut self) -> Result<Applied, Error> {
        let pending = self.workspace.list()?.only(&self.receipt.changeset);
        self.workspace.apply(&pending)
    }

    /// Keeps the copy on disk under an id, so a later sandbox session opens on it and its changes
    /// can be applied or reverted by another process (ADR 0053).
    pub fn keep(&self) -> Result<crate::KeptId, Error> {
        self.workspace.keep()
    }
}

/// What the guest runs to forget what it cached of its files (ADR 0057): the kernel writes what is
/// dirty, then drops its page cache, entries and inodes, so the next read asks the host again.
const FORGET: &str = "sync && echo 3 > /proc/sys/vm/drop_caches";

/// A new id for a sandbox session: 32 hex digits from the system's randomness.
fn session_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        );
        hasher.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

/// A sandbox session (ADR 0024): one guest over one copy, that runs commands one after another until
/// it is finished. Each command sees what the ones before it wrote. Dropping it discards it: the
/// guest is stopped, the relay closed, and both copies removed.
pub struct Session {
    open: Option<Open>,
    request: Request,
    grants: Vec<GrantRecord>,
    report: GuestReport,
    commands: Vec<CommandRecord>,
    /// Its id, which each path it publishes is recorded with (ADR 0053).
    id: String,
    /// Whether each command refreshes the copy before and publishes it after (ADR 0053).
    sync: bool,
}

/// What a sandbox session holds while it is open.
struct Open {
    guest: Box<dyn Guest>,
    relay: Box<dyn Relay>,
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
    /// the first error, with the workspace discarded.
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
        let decisions = relay.close();
        // What a command wrote outside its grants goes with the image's clone, whatever happened.
        let removed = image.discard();
        match (stopped, decisions, removed) {
            (Ok(usage), Ok(decisions), Ok(())) => Ok(Closed {
                decisions,
                workspace,
                usage,
            }),
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                let _ = workspace.discard();
                Err(error)
            }
        }
    }

    /// Ends everything and removes both copies. Errors are dropped: this is the path of a failure
    /// that is already being reported, or of a sandbox session nobody finished.
    fn discard(self) {
        if let Ok(Closed { workspace, .. }) = self.close() {
            let _ = workspace.discard();
        }
    }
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
    /// session: both copies are discarded, and every later call fails with
    /// [`Error::GuestLost`].
    ///
    /// With sync on (ADR 0053), the copy first takes in what its parent changed, and after the
    /// command its changes are published to the parent, whole or not at all; the outcome's `sync`
    /// says what was taken, what was published and what conflicted.
    pub fn exec(&mut self, command: GuestCommand) -> Result<GuestOutcome, Error> {
        let command = self.prepare(command, true);
        let taken = if self.sync {
            Some(self.changes()?.refresh())
        } else {
            None
        };
        let taken = match taken.transpose() {
            Ok(taken) => taken,
            Err(error) => return Err(self.end_on(error)),
        };
        self.forget_if_stale()?;
        let mut outcome = self.record(command, |guest, command| guest.exec(command))?;
        if let Some(taken) = taken {
            let by = crate::Provenance {
                session: self.id.clone(),
                command: self.commands.len() - 1,
            };
            let published = match self.changes()?.publish(&by) {
                Ok(published) => published,
                Err(error) => return Err(self.end_on(error)),
            };
            let mut conflicts = taken.conflicts;
            conflicts.extend(published.conflicts);
            conflicts.sort();
            conflicts.dedup();
            if let Some(last) = self.commands.last_mut() {
                last.published = published.published.clone();
                last.conflicts = conflicts.clone();
            }
            outcome.sync = Some(crate::SyncReport {
                taken: taken.taken,
                published: published.published,
                conflicts,
            });
        }
        Ok(outcome)
    }

    /// Makes the guest forget what it cached of the copy when the host changed it since (ADR 0057):
    /// the guest's file system serves an entry and a size it has cached for some seconds, and the
    /// share's cache cannot be turned off. The step is not a command of the session, and a guest
    /// that cannot do it ends the session, so no command reads a stale copy.
    fn forget_if_stale(&mut self) -> Result<(), Error> {
        let open = self.open.as_mut().ok_or_else(ended)?;
        if !open.workspace.take_stale() {
            return Ok(());
        }
        let mut forget = GuestCommand::new(["sh", "-c", FORGET]);
        forget.dir = Some("/".to_string());
        forget.env = vec![("PATH".into(), DEFAULT_PATH.into())];
        forget.timeout = Some(std::time::Duration::from_secs(30));
        let forgot = open.guest.exec(&forget);
        match forgot {
            Ok(outcome) if outcome.exit == crate::GuestExit::Code(0) => Ok(()),
            Ok(outcome) => Err(self.end_on(Error::WorkspaceFailed(std::io::Error::other(
                format!(
                    "the guest could not forget its cache of the copy: {:?}, {}",
                    outcome.exit,
                    String::from_utf8_lossy(&outcome.stderr)
                ),
            )))),
            Err(error) => Err(self.end_on(error)),
        }
    }

    /// A handle to the session's copy, to list, apply and revert from any thread while a command
    /// runs (ADR 0053).
    pub fn changes(&self) -> Result<Changes, Error> {
        self.open
            .as_ref()
            .map(|open| open.workspace.clone())
            .ok_or_else(ended)
    }

    /// The session's id, which every path it publishes to a parent is recorded with.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Ends the sandbox session on `error`, discarding what it holds, and returns the error.
    fn end_on(&mut self, error: Error) -> Error {
        if let Some(open) = self.open.take() {
            open.discard();
        }
        error
    }

    /// Runs `command` on a terminal of `rows` and `cols` (ADR 0033), as [`Session::exec`] runs one
    /// without: over the same copy, recorded in the receipt, and an error ends the sandbox session.
    /// `events` carries the input and the new sizes. A command on a terminal gets no
    /// non-interactive defaults (ADR 0027); its `TERM` is the caller's.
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
    /// `bin` folders on `PATH`, and the non-interactive defaults when `non_interactive`. The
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
            .map(|pack| format!("{}/bin", pack.guest_path()))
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
                    argv: command
                        .argv
                        .iter()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect(),
                    exit: outcome.exit,
                    published: Changeset::default(),
                    conflicts: vec![],
                });
                Ok(outcome)
            }
            Err(error) => {
                if let Some(open) = self.open.take() {
                    open.discard();
                }
                Err(error)
            }
        }
    }

    /// The relay's decisions so far, in order.
    pub fn decisions(&self) -> Vec<Decision> {
        self.open
            .as_ref()
            .map(|open| open.relay.decisions())
            .unwrap_or_default()
    }

    /// Ends the sandbox session: stops the guest, closes the relay, removes the image's clone, and
    /// returns one receipt for every command and the workspace to apply or discard.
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
                let _ = workspace.discard();
                return Err(error);
            }
        };
        let request = &self.request;
        // The rules are the project's as the copy was made, so a command cannot hide its changes.
        let rules = IgnoreRules::new(&ignore_files, &request.review);
        let (changeset, ignored) = rules.split(changes);
        let mut receipt = Receipt::new(
            request.image_digest.clone(),
            self.grants.clone(),
            &request.rules,
            decisions,
            changeset,
            &self.report,
            std::mem::take(&mut self.commands),
        );
        receipt.ignored = crate::IgnoredCount::of(&ignored);
        let log = workspace.log();
        receipt.applied = log.applied;
        receipt.reverted = log.reverted;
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
                resolved: pack.resolved,
            })
            .collect();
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
            open.discard();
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
            machine,
            egress,
            images,
            expected_build: expected_build.into(),
            disks: None,
        }
    }

    /// This sandbox, giving a read-only grant of many small files as a disk (ADR 0044): `writer`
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

    /// The request's grants as the guest gets them (ADR 0044): each read-only grant whose folder
    /// prefers a disk is written as an image, and the others stay shares. Returns the shares, the
    /// disks, the record of each grant for the receipt, and the images to remove.
    #[allow(clippy::type_complexity)]
    fn give_grants(
        &self,
        request: &Request,
    ) -> Result<(Vec<Grant>, Vec<crate::Disk>, Vec<GrantRecord>, TempImages), Error> {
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
            if let (crate::Access::ReadOnly, Some((writer, scratch))) = (grant.access, &self.disks)
            {
                if writer.measure(&grant.host)?.prefers_disk() {
                    let image = scratch.join(format!("grant-{}-{n}.img", std::process::id()));
                    // The image is the guest's from here on: it is removed whatever happens next.
                    images.0.push(image.clone());
                    let written =
                        writer
                            .write(&grant.host, &image)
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
                    disks.push(crate::Disk {
                        image,
                        guest: grant.guest.clone(),
                    });
                    continue;
                }
            }
            shares.push(grant.clone());
            records.push(record(grant, GrantTransport::Share, None, 0));
        }
        Ok((shares, disks, records, images))
    }

    /// Checks that the request's image has the request's digest, clones it, and checks it again
    /// (ADR 0011, ADR 0015). The image was the checked one before and after the clone was made, so the
    /// clone holds what was checked. On any failure nothing is left behind.
    fn clone_image(&self, request: &Request) -> Result<Box<dyn Workspace>, Error> {
        self.check_image(request)?;
        let image = self
            .cloner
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
            let _ = image.discard();
            return Err(error);
        }
        Ok(image)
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

    /// Opens a sandbox session (ADR 0024): clones the request's folder, checks and clones the image,
    /// opens a relay, and boots and checks a guest. On any failure nothing is left behind.
    pub fn open(&self, request: Request) -> Result<Session, Error> {
        self.open_with(request, false, |request| {
            self.cloner.clone_workspace(&request.source)
        })
    }

    /// Opens a sandbox session on the kept copy `id` of `kept` in place of a new clone (ADR 0053).
    /// The request's source must be the copy's source, or it is refused as
    /// [`crate::PolicyProblem::KeptSourceDiffers`]. A session already open on the copy refuses it
    /// with [`Error::KeptCopyBusy`]. With `sync`, which only a fork may have
    /// ([`crate::PolicyProblem::SyncWithoutParent`]), each command takes in what its parent changed
    /// before it runs and publishes its changes to the parent after. On a failure the kept copy
    /// stays as it was.
    pub fn open_kept(
        &self,
        kept: &dyn crate::KeptCopies,
        id: &crate::KeptId,
        request: Request,
        sync: bool,
    ) -> Result<Session, Error> {
        let info = kept
            .list()?
            .into_iter()
            .find(|info| &info.id == id)
            .ok_or_else(|| Error::KeptCopyUnknown { id: id.to_string() })?;
        if info.source != request.source {
            return Err(Error::PolicyInvalid(
                crate::PolicyProblem::KeptSourceDiffers(request.source.clone()),
            ));
        }
        if sync && info.parent.is_none() {
            return Err(Error::PolicyInvalid(
                crate::PolicyProblem::SyncWithoutParent(id.to_string()),
            ));
        }
        self.open_with(request, sync, |_| kept.open_for_session(id))
    }

    fn open_with(
        &self,
        request: Request,
        sync: bool,
        workspace: impl FnOnce(&Request) -> Result<Box<dyn Workspace>, Error>,
    ) -> Result<Session, Error> {
        if request
            .grants
            .iter()
            .any(|grant| grant.guest == WORKSPACE_GUEST_PATH)
        {
            return Err(Error::PolicyInvalid(
                crate::PolicyProblem::DuplicateGuestPath(WORKSPACE_GUEST_PATH.to_string()),
            ));
        }
        check_sockets(&request)?;
        // The grants come first: an image that cannot be written stops the request before anything is
        // copied or started, and the images are removed on every way out of this function.
        let (shares, grant_disks, mut records, grant_images) = self.give_grants(&request)?;
        let workspace = workspace(&request)?;
        let image = match self.clone_image(&request) {
            Ok(image) => image,
            Err(error) => {
                let _ = workspace.discard();
                return Err(error);
            }
        };
        let relay = match self.egress.open(&request.rules) {
            Ok(relay) => relay,
            Err(error) => {
                let _ = image.discard();
                let _ = workspace.discard();
                return Err(error);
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
                    let _ = relay.close();
                    let _ = image.discard();
                    let _ = workspace.discard();
                    return Err(error);
                }
            }
        }
        let workspace_grant = Grant {
            host: workspace.root().to_path_buf(),
            guest: WORKSPACE_GUEST_PATH.to_string(),
            access: crate::Access::ReadWrite,
        };
        records.insert(
            0,
            GrantRecord {
                host: workspace_grant.host.clone(),
                guest: workspace_grant.guest.clone(),
                access: workspace_grant.access,
                transport: GrantTransport::Share,
                image_digest: None,
                skipped: 0,
            },
        );
        let mut grants = vec![workspace_grant];
        grants.extend(shares);
        // Each pack is a read-only disk, which the start checks see as a mount like any other (ADR 0043).
        let disks: Vec<crate::Disk> = request
            .toolchains
            .iter()
            .map(|pack| crate::Disk {
                image: pack.image.clone(),
                guest: pack.guest_path(),
            })
            .chain(grant_disks)
            .collect();
        let world = World {
            image: image.root().to_path_buf(),
            image_digest: request.image_digest.clone(),
            grants,
            disks,
            memory_mib: request.memory_mib,
            cpus: request.cpus,
            relay: Some(relay.address().to_path_buf()),
            trust: relay.trust_anchor(),
            ports: request
                .ports
                .iter()
                .copied()
                .chain(request.sockets.iter().map(|socket| socket.port))
                .zip(&links)
                .map(|(port, link)| (port, link.address().to_path_buf()))
                .collect(),
            proxy_port: request.proxy_port,
        };
        match boot_checked(self.machine, &world, &self.expected_build) {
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
                id: session_id(),
                sync,
            }),
            Err(error) => {
                for link in links {
                    link.close();
                }
                let _ = relay.close();
                let _ = image.discard();
                let _ = workspace.discard();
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

//! The composition of the VM sandbox, moved here from the command so another product
//! runs the same one.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use poet_proc_process::System;
use poet_sandbox::{
    Access, Changes, Error as SandboxError, Grant, HostSocket, KeptCopies, KeptId, PolicyProblem,
    Request, RootImage, Run, Sandbox, Seed, Session,
};
use poet_sandbox_clone::{DiskCloner, LayerCloner, LayerKept};
use poet_sandbox_data::{Hold, Locations, Workspace};
use poet_sandbox_packs::core::InstallWorld;
use poet_sandbox_packs::{PackCheck, PackRef, Packs, ReadyPack};
use poet_sandbox_policy::{Context, Policy, PolicyFile, Source};
use poet_sandbox_relay::RelayEgress;
use serde_json::Value as Json;

use crate::{MadeSeed, Secrets, Seeds, VmError};

/// poet-sandbox's lock of the root pack, in the packs' folder, in potion's lock format.
pub const ROOT_LOCK: &str = "root.lock";

/// Whether this system has a poet-vm platform, so the VM sandbox can run (ADR kk9u).
const VM_PLATFORM: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

/// Why the VM sandbox does not run on a system without a poet-vm platform.
const NO_PLATFORM: &str =
    "the VM sandbox runs on macOS on Apple silicon; poet-vm has no platform on this system yet";

/// A step of [`Vm::prepare`] that takes time, for a caller to show: each is one line of progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<'a> {
    /// A pack, the root's or a toolchain's, is being installed, or its disk image written.
    Pack(&'a str),
}

/// The VM sandbox on this machine: where poet-sandbox keeps its data and its secrets, the runner that
/// boots a world, the flag that interrupts a command, and the install world that builds a pack this
/// machine does not keep yet.
pub struct Vm {
    secrets: Secrets,
    runner: PathBuf,
    interrupted: Arc<AtomicBool>,
    install_world: Option<Box<dyn InstallWorld + Send + Sync>>,
    /// Whether this sandbox is an install world's: a world roots in the kept userland pack, or in
    /// potion's bootstrap root when none is kept, and never builds a pack.
    install_root: bool,
    /// The bootstrap root, once made, for as long as this sandbox lives.
    bootstrap: std::sync::Mutex<Option<Bootstrap>>,
    /// How the bootstrap root's packages are fetched: poet-sandbox's download adapter, or a test's.
    bootstrap_fetch: Box<dyn poet_sandbox_packs::bootstrap::Fetch + Send>,
}

/// potion's bootstrap root, written in a folder of its own in the system's temporary folder and
/// removed with it.
struct Bootstrap {
    folder: PathBuf,
    root: RootImage,
}

impl Drop for Bootstrap {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// The root of a world, as [`Vm::prepare`] chose it.
enum Root {
    /// A userland pack this machine keeps, checked beside the boot as the other packs are.
    Pack(ReadyPack),
    /// potion's bootstrap root, just written from pinned packages.
    Bootstrap(RootImage),
}

/// What [`Vm::prepare`] gives: the request a sandbox session opens with, the workspace it holds,
/// and the check of the packs, which runs beside the boot.
pub struct Prepared {
    request: Request,
    workspace: Workspace,
    check: PackCheck,
    source: &'static str,
    layers: Option<PathBuf>,
    /// The seeds asked for, each its path and digest, found in the workspace's store and checked
    /// when the session opens.
    seeds: Vec<(String, String)>,
}

/// A sandbox session of the VM sandbox, open: the core's [`Session`], and the hold on the workspace,
/// so the workspace is not renamed or deleted while it runs. Dropping it ends the session.
pub struct VmSession {
    session: Session,
    source: &'static str,
    _hold: Hold,
    // Drop after the session has stopped the runner, relay and port links.
    _sockets: tempfile::TempDir,
}

/// Keep the longest socket below the adapters' 100-byte limit. Both
/// temporary names use six random bytes. The runner and port paths are shorter.
fn socket_folder(temp: &Path) -> Result<tempfile::TempDir, SandboxError> {
    use std::os::unix::fs::PermissionsExt;

    let longest = temp.join("avXXXXXX/relayXXXXXX/relay.sock");
    let parent = if longest.as_os_str().len() < 100 {
        temp
    } else {
        Path::new("/tmp")
    };
    tempfile::Builder::new()
        .prefix("av")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
        .map_err(|source| SandboxError::SandboxUnavailable {
            missing: format!("a private folder for VM sockets in {}", parent.display()),
            source,
        })
}

impl Vm {
    /// The VM sandbox with these locations and secret store, and `runner`, the binary
    /// `poet-sandbox-vm-runner` signed with the hypervisor entitlement (ADR nbn5). `interrupted` is
    /// the flag that stops a command, as Ctrl-C sets it.
    pub fn new(secrets: Secrets, runner: impl Into<PathBuf>, interrupted: Arc<AtomicBool>) -> Vm {
        Vm {
            secrets,
            runner: runner.into(),
            interrupted,
            install_world: None,
            install_root: false,
            bootstrap: std::sync::Mutex::new(None),
            bootstrap_fetch: Box::new(poet_sandbox_download::HttpDownload::new()),
        }
    }

    /// This VM sandbox, with `world` to build a pack this machine does not keep, the userland
    /// pack of the world's root among them: potion's install world, such as `poet-sandbox-install`'s.
    /// Without one, a missing pack gives `toolchain_no_install_world`. Kept images
    /// needing an explicit workspace pin give `toolchain_not_locked`.
    pub fn with_install_world(mut self, world: Box<dyn InstallWorld + Send + Sync>) -> Vm {
        self.install_world = Some(world);
        self
    }

    /// This VM sandbox as potion's install world's: a world roots in the userland pack this
    /// machine keeps, or, when it keeps none, in potion's bootstrap root, the userland's pinned
    /// packages unpacked on the host, which holds every command a plan runs. The bootstrap root is
    /// written once, in the system's temporary folder, and removed when this sandbox is dropped.
    /// It never builds a pack, so an install never starts another.
    pub fn with_install_root(mut self) -> Vm {
        self.install_root = true;
        self
    }

    /// This VM sandbox, fetching the bootstrap root's packages through `fetch` in place of
    /// poet-sandbox's download adapter. Each file is still checked against its pin.
    pub fn with_bootstrap_fetch(
        mut self,
        fetch: Box<dyn poet_sandbox_packs::bootstrap::Fetch + Send>,
    ) -> Vm {
        self.bootstrap_fetch = fetch;
        self
    }

    /// The VM sandbox as the command finds it: this user's locations, this system's secret store,
    /// and the runner beside the running program.
    pub fn here(interrupted: Arc<AtomicBool>) -> Result<Vm, VmError> {
        let secrets = Secrets::here()?;
        let exe = std::env::current_exe().map_err(poet_sandbox_data::DataError::Io)?;
        Ok(Vm::new(
            secrets,
            poet_sandbox_data::vm_runner_beside(&exe),
            interrupted,
        ))
    }

    /// Where poet-sandbox keeps its data.
    pub fn locations(&self) -> &Locations {
        self.secrets.locations()
    }

    /// The workspaces' secrets and the receipt key.
    pub fn secrets(&self) -> &Secrets {
        &self.secrets
    }

    /// The store of kept copies.
    pub fn kept(&self) -> LayerKept {
        LayerKept::new(self.locations().kept_dir())
    }

    /// The policy file of the workspace of `dir`, when `dir` is in a workspace, for
    /// [`Source::find`]. Nothing is made.
    pub fn workspace_policy(&self, dir: &Path) -> Option<PathBuf> {
        let source = std::fs::canonicalize(dir).ok()?;
        let workspace = self.locations().workspace_of(&source).ok()?;
        self.locations().policy_location(&workspace).ok()
    }

    /// The packs of the policy's `toolchains`, as references. Nothing is installed, so a pack that
    /// cannot be named is refused before anything is made.
    pub fn packs(&self, file: &PolicyFile) -> Result<Vec<PackRef>, VmError> {
        Ok(poet_sandbox_policy::toolchains_of(&file.toolchains)?)
    }

    /// Count required packs already available locally. No install world is provided, so a
    /// missing pack stays missing. The guest still verifies images when it starts.
    pub fn cached_packs(
        &self,
        file: &PolicyFile,
        policy: Option<&Path>,
    ) -> Result<(usize, usize), VmError> {
        let folder = self.locations().toolchains_dir();
        let packs = Packs::new(&folder);
        let root = PackRef::parse(&format!(
            "userland@{}",
            poet_sandbox_packs::USERLAND_VERSION
        ))?;
        let references = self.packs(file)?;
        let lock = policy.map(poet_sandbox_packs::lock_path);
        let cached = |reference: &PackRef, path: Option<&Path>| {
            packs
                .cached(reference, path, &poet_sandbox_image::CarboyWriter)
                .map(usize::from)
        };
        let mut present = cached(&root, Some(&folder.join(ROOT_LOCK)))?;
        for reference in &references {
            present += cached(reference, lock.as_deref())?;
        }
        Ok((present, 1 + references.len()))
    }

    /// Makes each pack ready on this machine: kept already, or installed by the install world and
    /// locked beside a policy that is a file ([`Packs::ensure`]).
    pub fn ensure_packs(
        &self,
        refs: &[PackRef],
        source: &Source,
        progress: &dyn Fn(Event<'_>),
    ) -> Result<Vec<ReadyPack>, VmError> {
        self.ensure_packs_with_lock(refs, source.lock(), progress)
    }

    fn ensure_packs_with_lock(
        &self,
        refs: &[PackRef],
        lock: Option<PathBuf>,
        progress: &dyn Fn(Event<'_>),
    ) -> Result<Vec<ReadyPack>, VmError> {
        let packs =
            Packs::new(self.locations().toolchains_dir()).with_interrupt(self.interrupted.clone());
        let world = self
            .install_world
            .as_deref()
            .map(|world| world as &dyn InstallWorld);
        let say = |line: &str| progress(Event::Pack(line));
        Ok(refs
            .iter()
            .map(|reference| {
                packs.ensure(
                    reference,
                    lock.as_deref(),
                    world,
                    &poet_sandbox_image::CarboyWriter,
                    &say,
                )
            })
            .collect::<Result<_, _>>()?)
    }

    /// Refuses a system without a poet-vm platform with `sandbox_unsupported`, and a machine
    /// without the runner with `sandbox_unavailable`, naming the file, before anything is made.
    fn check_runner(&self) -> Result<(), VmError> {
        if !VM_PLATFORM {
            return Err(SandboxError::SandboxUnsupported {
                reason: NO_PLATFORM,
            }
            .into());
        }
        if !self.runner.is_file() {
            return Err(SandboxError::SandboxUnavailable {
                missing: poet_sandbox_engine::missing_runner(&self.runner),
                source: io::Error::from(io::ErrorKind::NotFound),
            }
            .into());
        }
        Ok(())
    }

    /// Everything a sandbox session over the project in `dir` needs before it opens: the
    /// workspace of `dir` (which must exist: making one, and asking about it, is the caller's), the
    /// policy `file` checked against the sandbox's rules with the workspace's secrets, the world's
    /// root (potion's userland pack), the receipt key, and the packs made ready. Packs are
    /// installed last, so a request that fails for another reason installs nothing. A system
    /// without a poet-vm platform is `sandbox_unsupported`.
    pub fn prepare(
        &self,
        dir: &Path,
        file: PolicyFile,
        source: &Source,
        progress: &dyn Fn(Event<'_>),
    ) -> Result<Prepared, VmError> {
        self.check_runner()?;
        let packs = self.packs(&file)?;
        let project = std::fs::canonicalize(dir).map_err(poet_sandbox_data::DataError::Io)?;
        let workspace = self.locations().workspace_of(&project)?;
        // A store that refuses is reported as itself, not as a policy that is not valid.
        let refused = std::cell::RefCell::new(None);
        let secret = |name: &str| {
            self.secrets.read(&workspace, name).map_err(|error| {
                let text = error.to_string();
                refused.borrow_mut().get_or_insert(error);
                text
            })
        };
        let policy = Policy::from_file(
            file,
            &Context {
                home: self.locations().home(),
                secret: &secret,
            },
        );
        let policy = match (policy, refused.into_inner()) {
            (Err(_), Some(error)) => return Err(error),
            (policy, _) => policy?,
        };
        let root = if self.install_root {
            self.install_root_of(progress)?
        } else {
            Root::Pack(self.root_pack(progress)?)
        };
        // The key is read, or made, now, so a key that cannot be used costs no run.
        let key = self.secrets.receipt_key()?;
        // Its first seal sets up what a seal needs. That runs beside the world's boot, so the
        // receipt at the end does not wait for it.
        std::thread::spawn(move || key.warm());
        let lock = match source.lock() {
            Some(path) => Some(path),
            None if matches!(source, Source::Default) && !packs.is_empty() => Some(
                poet_sandbox_packs::lock_path(&self.locations().policy_file(&workspace)?),
            ),
            None => None,
        };
        let mut ready = self.ensure_packs_with_lock(&packs, lock, progress)?;
        let root_image = match root {
            Root::Pack(pack) => {
                let image = RootImage {
                    image: pack.image.clone(),
                    image_digest: pack.image_digest.clone(),
                };
                ready.push(pack);
                image
            }
            Root::Bootstrap(image) => image,
        };
        let check = Packs::new(self.locations().toolchains_dir()).check_in_background(&ready);
        ready.truncate(packs.len());
        let toolchains = ready.iter().map(ReadyPack::mount).collect();
        Ok(Prepared {
            request: Request {
                source: project,
                grants: policy.grants,
                rules: policy.rules,
                memory_mib: policy.memory_mib,
                cpus: policy.cpus,
                review: policy.review,
                skip: policy.skip,
                skip_ignored: policy.skip_ignored,
                toolchains,
                ports: policy.ports,
                proxy_port: policy.proxy_port,
                sockets: policy.sockets,
                terminal: false,
                layer: false,
                root_image,
                seeds: vec![],
            },
            workspace,
            check,
            source: source.name(),
            layers: None,
            seeds: vec![],
        })
    }

    /// potion's userland pack, the root of a world: kept already, or built by the install world.
    /// It is locked in poet-sandbox's own lock, [`ROOT_LOCK`] in the packs' folder, not beside the
    /// policy, which names only the toolchains it asks for.
    fn root_pack(&self, progress: &dyn Fn(Event<'_>)) -> Result<ReadyPack, VmError> {
        let reference = PackRef::parse(&format!(
            "userland@{}",
            poet_sandbox_packs::USERLAND_VERSION
        ))?;
        let folder = self.locations().toolchains_dir();
        let lock = folder.join(ROOT_LOCK);
        let packs = Packs::new(folder).with_interrupt(self.interrupted.clone());
        let world = self
            .install_world
            .as_deref()
            .map(|world| world as &dyn InstallWorld);
        let say = |line: &str| progress(Event::Pack(line));
        Ok(packs.ensure(
            &reference,
            Some(&lock),
            world,
            &poet_sandbox_image::CarboyWriter,
            &say,
        )?)
    }

    /// The root of an install world's session: the userland pack this machine keeps, else potion's
    /// bootstrap root, written once for this sandbox. A bootstrap that cannot be written, as with
    /// no network, is `sandbox_unavailable`, with potion's code as its cause.
    fn install_root_of(&self, progress: &dyn Fn(Event<'_>)) -> Result<Root, VmError> {
        let reference = PackRef::parse(&format!(
            "userland@{}",
            poet_sandbox_packs::USERLAND_VERSION
        ))?;
        let folder = self.locations().toolchains_dir();
        let lock = folder.join(ROOT_LOCK);
        let packs = Packs::new(folder).with_interrupt(self.interrupted.clone());
        let say = |line: &str| progress(Event::Pack(line));
        match packs.ensure(
            &reference,
            Some(&lock),
            None,
            &poet_sandbox_image::CarboyWriter,
            &say,
        ) {
            Ok(ready) => return Ok(Root::Pack(ready)),
            Err(
                poet_sandbox_packs::PackError::NoInstallWorld { .. }
                | poet_sandbox_packs::PackError::NotLocked { .. },
            ) => {}
            Err(error) => return Err(error.into()),
        }
        let mut made = self
            .bootstrap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if made.is_none() {
            say(&format!(
                "writing the bootstrap root of {reference} from its pinned packages"
            ));
            *made = Some(write_bootstrap(self.bootstrap_fetch.as_ref())?);
        }
        let root = made.as_ref().map(|b| b.root.clone());
        Ok(Root::Bootstrap(root.expect("written above")))
    }

    /// Opens a sandbox session over a new copy of the project.
    pub fn open(&self, prepared: Prepared) -> Result<VmSession, VmError> {
        self.open_with(prepared, None)
    }

    /// Opens a sandbox session on the kept copy `id`, as it was left. The
    /// request's source is the project the copy was made from.
    pub fn open_kept(&self, id: &KeptId, prepared: Prepared) -> Result<VmSession, VmError> {
        self.open_with(prepared, Some(id))
    }

    fn open_with(&self, prepared: Prepared, kept: Option<&KeptId>) -> Result<VmSession, VmError> {
        let Prepared {
            request,
            workspace,
            check,
            source,
            layers,
            seeds,
        } = prepared;
        self.check_runner()?;
        let locations = self.locations();
        let hold = locations.hold(&workspace)?;
        let request = self.seeded(request, &workspace, &seeds, kept.is_some())?;
        // The project is not copied: the guest reads it through a layer. The world's root folder
        // starts empty, over its root image.
        let copies = locations.copies_dir(&workspace)?;
        let cloner =
            LayerCloner::new(layers.as_ref().unwrap_or(&copies)).with_kept(locations.kept_dir());
        let root_cloner = DiskCloner::new(&copies);
        let store = self.kept();
        let sockets = socket_folder(&std::env::temp_dir())?;
        let egress = RelayEgress::new(sockets.path());
        let machine = poet_sandbox_engine::BelljarMachine::new(
            Box::new(System::new(self.interrupted.clone())),
            self.runner.clone(),
        )
        .with_socket_folder(sockets.path());
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_engine::build())
            .with_root_cloner(&root_cloner);
        let session = match kept {
            None => sandbox.open(request)?,
            Some(id) => sandbox.open_kept(&store, id, request)?,
        };
        // The packs' check ran beside the boot; no command runs before it passes.
        check.wait()?;
        Ok(VmSession {
            session,
            source,
            _hold: hold,
            _sockets: sockets,
        })
    }

    /// `request` with the seeds `seeds`, each found in the store of `workspace` and checked. A
    /// session on a kept copy takes none. The core's rules run first, so a path it refuses costs
    /// no read of an image; then each image is read whole and its SHA-256 compared with its digest.
    fn seeded(
        &self,
        mut request: Request,
        workspace: &Workspace,
        seeds: &[(String, String)],
        kept: bool,
    ) -> Result<Request, VmError> {
        if seeds.is_empty() {
            return Ok(request);
        }
        if kept {
            return Err(SandboxError::PolicyInvalid(PolicyProblem::SeedWithKeptCopy).into());
        }
        let store = Seeds::new(self.locations().seeds_dir(workspace)?);
        request.seeds = seeds
            .iter()
            .map(|(path, digest)| Seed {
                path: path.clone(),
                image: PathBuf::new(),
                digest: digest.clone(),
            })
            .collect();
        poet_sandbox::check_seeds(&request)?;
        for seed in &mut request.seeds {
            seed.image = store.image(&seed.digest)?;
        }
        Ok(request)
    }

    /// The seeds of the workspace of `dir`, which must exist.
    pub fn seeds(&self, dir: &Path) -> Result<Seeds, VmError> {
        let project = std::fs::canonicalize(dir).map_err(poet_sandbox_data::DataError::Io)?;
        let workspace = self.locations().workspace_of(&project)?;
        Ok(Seeds::new(self.locations().seeds_dir(&workspace)?))
    }

    /// Makes a seed of what a guest left at `path` of the kept copy `id`, relative to the copy,
    /// with only the paths `only` under it when any are given, and keeps it with `label` in the
    /// store of the workspace of the copy's project ([`Seeds::make`]). The copy is held against
    /// every session while it is read: refused with `kept_copy_busy` while a session holds it.
    pub fn make_seed(
        &self,
        id: &KeptId,
        path: &str,
        only: &[String],
        label: &str,
    ) -> Result<MadeSeed, VmError> {
        let store = self.kept();
        let source = store.info(id)?.source;
        let workspace = self.locations().workspace_of(&source)?;
        let _workspace_hold = self.locations().hold(&workspace)?;
        let seeds = Seeds::new(self.locations().seeds_dir(&workspace)?);
        let copy = store.open(id)?;
        let _copy_hold = copy.hold()?;
        let layer = copy
            .layer()
            .ok_or(SandboxError::PolicyInvalid(PolicyProblem::SeedWithoutLayer))?;
        seeds.make(
            &layer.dir.join(poet_sandbox::LAYER_UPPER),
            path,
            only,
            label,
        )
    }

    /// A run's receipt in its JSON form, its boundary log sealed with this user's key, read from
    /// the secret store once.
    pub fn receipt_json(&self, receipt: &poet_sandbox::Receipt) -> Result<Json, VmError> {
        let key = self.secrets.receipt_key()?;
        Ok(poet_sandbox_receipt::receipt_json(receipt, &key)?)
    }

    /// The signature of a receipt in its JSON form, with this user's key, read from the
    /// secret store once.
    pub fn sign(&self, receipt: &Json) -> Result<Json, VmError> {
        Ok(self.secrets.receipt_key()?.sign(receipt)?)
    }
}

impl Prepared {
    pub(crate) fn has_seeds(&self) -> bool {
        !self.seeds.is_empty() || !self.request.seeds.is_empty()
    }

    /// The request the sandbox session will open with.
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// Adds a read-only grant of the host folder `host` at the guest path `guest`, for what the
    /// caller gives the guest that no person writes in a policy, such as its own program. It cannot
    /// widen the policy: the grant is read-only, and a guest path already used is refused when the
    /// session opens.
    pub fn add_read_only(&mut self, host: impl Into<PathBuf>, guest: impl Into<String>) {
        self.request.grants.push(Grant {
            host: host.into(),
            guest: guest.into(),
            access: Access::ReadOnly,
        });
    }

    /// Adds the seed `digest` of the workspace's store at `path`, relative to the project (ADR
    /// zkbg): the guest sees the seed's image there, read only, and what it writes there goes to
    /// the copy. When the session opens, a session on a kept copy is refused, then the path is
    /// checked by the core's rules (`policy_invalid`, `seed_path_shown`), then the image is found
    /// (`seed_not_found`) and its SHA-256 compared with `digest` (`seed_changed`).
    pub fn add_seed(&mut self, path: impl Into<String>, digest: impl Into<String>) {
        self.seeds.push((path.into(), digest.into()));
    }

    /// Says that the session runs a command on a terminal.
    pub fn use_terminal(&mut self) {
        self.request.terminal = true;
    }

    /// Says that the session's copy is kept when it ends, which a layer gives.
    pub fn keep_copy(&mut self) {
        self.request.layer = true;
    }

    /// Makes the session's layer, the folder that holds what the command writes, in `dir` in place
    /// of the workspace's copies folder. `dir` must exist. What the command writes lands on `dir`'s
    /// file system, so it tells apart names that differ only in case exactly when that file system
    /// does: a caller whose folder is on a case-sensitive volume puts `dir` on that volume too.
    pub fn place_layer_in(&mut self, dir: impl Into<PathBuf>) {
        self.request.layer = true;
        self.layers = Some(dir.into());
    }

    /// Adds a host socket the guest reaches at its port, checked by the same rules as
    /// the policy's when the session opens.
    pub fn add_socket(&mut self, socket: HostSocket) {
        self.request.sockets.push(socket);
    }

    /// Grants the socket of a channel's `listener` at the guest's port `port`: a
    /// program in the guest reaches it with `Channel::connect(("127.0.0.1", port))`. The same
    /// grant as [`Prepared::add_socket`], checked by the same rules when the session opens.
    pub fn add_channel(&mut self, listener: &poet_sandbox_channel::Listener, port: u16) {
        self.add_socket(HostSocket {
            path: listener.path().to_path_buf(),
            port,
        });
    }
}

impl VmSession {
    /// The core's sandbox session, to run commands in.
    pub fn session(&mut self) -> &mut Session {
        &mut self.session
    }

    /// A handle to the session's copy.
    pub fn changes(&self) -> Result<Changes, VmError> {
        Ok(self.session.changes()?)
    }

    /// Ends the session and gives its run, whose receipt says where the policy was read from
    ///.
    pub fn finish(self) -> Result<Run, VmError> {
        let VmSession {
            session, source, ..
        } = self;
        let mut run = session.finish()?;
        run.receipt.policy = Some(source.to_string());
        Ok(run)
    }
}

/// Writes potion's bootstrap root in a new folder of the system's temporary folder, removed on a
/// failure and when the [`Bootstrap`] is dropped.
fn write_bootstrap(fetch: &dyn poet_sandbox_packs::bootstrap::Fetch) -> Result<Bootstrap, VmError> {
    let unavailable = |detail: String, code: &'static str| {
        VmError::Sandbox(SandboxError::SandboxUnavailable {
            missing: format!("potion's bootstrap root, the first root of an install: {detail}"),
            source: io::Error::other(code),
        })
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let folder = std::env::temp_dir().join(format!(
        "poet-sandbox-bootstrap-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir(&folder).map_err(|e| unavailable(e.to_string(), "bootstrap_io"))?;
    // Made first, so a failure below removes the folder as it is dropped.
    let mut bootstrap = Bootstrap {
        folder,
        root: RootImage {
            image: PathBuf::new(),
            image_digest: String::new(),
        },
    };
    let written = poet_sandbox_packs::bootstrap::write_bootstrap(
        std::env::consts::ARCH,
        fetch,
        &bootstrap.folder.join("root.img"),
    )
    .map_err(|e| unavailable(e.to_string(), e.code()))?;
    bootstrap.root = RootImage {
        image: written.image,
        image_digest: written.image_digest,
    };
    Ok(bootstrap)
}

#[cfg(test)]
mod socket_tests {
    use super::*;
    use poet_sandbox::{Egress, EgressRules};
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    #[test]
    fn a_long_temporary_path_keeps_the_relay_private_until_close_or_drop() {
        let temp = tempfile::tempdir().unwrap();
        let long = temp.path().join("a".repeat(110));
        std::fs::create_dir(&long).unwrap();
        for close in [true, false] {
            let folder = socket_folder(&long).unwrap();
            let parent = folder.path().to_owned();
            assert_eq!(
                parent.metadata().unwrap().permissions().mode() & 0o777,
                0o700
            );
            let relay = RelayEgress::new(&parent)
                .open(&EgressRules::default())
                .unwrap();
            let path = relay.address().to_owned();
            assert!(path.starts_with(&parent));
            assert!(path.metadata().unwrap().file_type().is_socket());
            if close {
                relay.close().unwrap();
            } else {
                drop(relay);
            }
            assert!(!path.exists());
            drop(folder);
            assert!(!parent.exists());
        }
    }

    #[test]
    fn a_short_temporary_path_stays_in_use() {
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        let folder = socket_folder(temp.path()).unwrap();
        assert_eq!(folder.path().parent(), Some(temp.path()));
    }
}

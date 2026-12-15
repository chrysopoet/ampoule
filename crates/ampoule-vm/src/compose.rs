//! The composition of the VM sandbox, moved here from the command so another product
//! runs the same one.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use ampoule_clone::{DiskCloner, LayerCloner, LayerKept};
use ampoule_data::{Hold, Locations, Workspace};
use ampoule_krun::KrunMachine;
use ampoule_policy::{Context, Policy, PolicyFile, Source};
use ampoule_potion::{PackCheck, PackRef, Packs, ReadyPack};
use ampoule_relay::RelayEgress;
use ampoule_sandbox::{
    Access, BelljarPorts, Changes, Error as SandboxError, Grant, HostSocket, KeptId, Request,
    RootImage, Run, Sandbox, Session, Tier, TierChoice,
};
use potion::InstallWorld;
use sequester_process::System;
use serde_json::Value as Json;

use crate::{Secrets, VmError};

/// Whether this system has a belljar platform, so the belljar tier can be offered (ADR kk9u).
/// ampoule's lock of the root pack, in the packs' folder, in potion's lock format.
pub const ROOT_LOCK: &str = "root.lock";

const BELLJAR_PLATFORM: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

/// A step of [`Vm::prepare`] that takes time, for a caller to show: each is one line of progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<'a> {
    /// The base image is being fetched.
    Image(&'a str),
    /// A toolchain pack is being installed, or its disk image written.
    Pack(&'a str),
}

/// The VM sandbox on this machine: where ampoule keeps its data and its secrets, the runner that
/// boots a guest, the flag that interrupts a command, and the install world that builds a pack this
/// machine does not keep yet.
pub struct Vm {
    secrets: Secrets,
    runner: PathBuf,
    belljar_runner: Option<PathBuf>,
    interrupted: Arc<AtomicBool>,
    install_world: Option<Box<dyn InstallWorld + Send + Sync>>,
    /// Whether this sandbox is an install world's: a world on the belljar tier roots in the kept
    /// userland pack, or in potion's bootstrap root when none is kept, and never builds a pack.
    install_root: bool,
    /// The bootstrap root, once made, for as long as this sandbox lives.
    bootstrap: std::sync::Mutex<Option<Bootstrap>>,
    /// How the bootstrap root's packages are fetched: ampoule's download adapter, or a test's.
    bootstrap_fetch: Box<dyn ampoule_potion::bootstrap::Fetch + Send>,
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

/// The root of a world on the belljar tier, as [`Vm::prepare`] chose it.
enum Root {
    /// A userland pack this machine keeps, checked beside the boot as the other packs are.
    Pack(ReadyPack),
    /// potion's bootstrap root, just written from pinned packages.
    Bootstrap(RootImage),
}

/// potion's bootstrap fetch over ampoule's download adapter: each file is downloaded into the
/// system's temporary folder, read back and removed.
struct DownloadFetch;

impl ampoule_potion::bootstrap::Fetch for DownloadFetch {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, ampoule_potion::bootstrap::FetchFailed> {
        use ampoule_image::Download;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let failed = |e: io::Error| ampoule_potion::bootstrap::FetchFailed {
            detail: e.to_string(),
        };
        let file = std::env::temp_dir().join(format!(
            "ampoule-fetch-{}-{}.partial",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let read = ampoule_download::HttpDownload::new()
            .fetch(url, &file)
            .and_then(|()| std::fs::read(&file));
        let _ = std::fs::remove_file(&file);
        read.map_err(failed)
    }
}

/// What [`Vm::prepare`] gives: the request a sandbox session opens with, the workspace it holds,
/// and the check of the packs, which runs beside the boot.
pub struct Prepared {
    request: Request,
    workspace: Workspace,
    check: PackCheck,
    source: &'static str,
    layers: Option<PathBuf>,
}

/// A sandbox session of the VM sandbox, open: the core's [`Session`], and the hold on the workspace,
/// so the workspace is not renamed or deleted while it runs. Dropping it ends the session.
pub struct VmSession {
    session: Session,
    source: &'static str,
    _hold: Hold,
}

impl Vm {
    /// The VM sandbox with these locations and secret store, and this runner. `interrupted` is the
    /// flag that stops a command, as Ctrl-C sets it.
    pub fn new(secrets: Secrets, runner: impl Into<PathBuf>, interrupted: Arc<AtomicBool>) -> Vm {
        Vm {
            secrets,
            runner: runner.into(),
            belljar_runner: None,
            interrupted,
            install_world: None,
            install_root: false,
            bootstrap: std::sync::Mutex::new(None),
            bootstrap_fetch: Box::new(DownloadFetch),
        }
    }

    /// This VM sandbox, also able to run a session on the belljar tier with `runner`, the binary
    /// `ampoule-belljar-runner` signed with the hypervisor entitlement (ADR kk9u). The tier is
    /// offered to the core's choice only while the file is there; without it every session runs on
    /// the microVM, and a request that names the belljar tier is `sandbox_unavailable`.
    pub fn with_belljar_runner(mut self, runner: impl Into<PathBuf>) -> Vm {
        self.belljar_runner = Some(runner.into());
        self
    }

    /// This VM sandbox, with `world` to build a pack the policy names that this machine does not
    /// keep: potion's install world, such as `ampoule-install`'s. Without one, such a pack is
    /// refused with `toolchain_no_install_world`; a pack already kept needs none.
    pub fn with_install_world(mut self, world: Box<dyn InstallWorld + Send + Sync>) -> Vm {
        self.install_world = Some(world);
        self
    }

    /// This VM sandbox as potion's install world's: a world on the belljar tier roots in the
    /// userland pack this machine keeps, or, when it keeps none, in potion's bootstrap root, the
    /// userland's pinned packages unpacked on the host, which holds every command a plan runs. The
    /// bootstrap root is written once, in the system's temporary folder, and removed when this
    /// sandbox is dropped. It never builds a pack, so an install never starts another.
    pub fn with_install_root(mut self) -> Vm {
        self.install_root = true;
        self
    }

    /// This VM sandbox, fetching the bootstrap root's packages through `fetch` in place of
    /// ampoule's download adapter. Each file is still checked against its pin.
    pub fn with_bootstrap_fetch(
        mut self,
        fetch: Box<dyn ampoule_potion::bootstrap::Fetch + Send>,
    ) -> Vm {
        self.bootstrap_fetch = fetch;
        self
    }

    /// The VM sandbox as the command finds it: this user's locations, this system's secret store,
    /// and the runners of both tiers beside the running program.
    pub fn here(interrupted: Arc<AtomicBool>) -> Result<Vm, VmError> {
        let secrets = Secrets::here()?;
        let exe = std::env::current_exe().map_err(ampoule_data::DataError::Io)?;
        Ok(
            Vm::new(secrets, ampoule_data::runner_beside(&exe), interrupted)
                .with_belljar_runner(ampoule_data::belljar_runner_beside(&exe)),
        )
    }

    /// Where ampoule keeps its data.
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
        self.locations().policy_file(&workspace).ok()
    }

    /// The packs of the policy's `toolchains`, as references. Nothing is installed, so a pack that
    /// cannot be named is refused before anything is made.
    pub fn packs(&self, file: &PolicyFile) -> Result<Vec<PackRef>, VmError> {
        Ok(ampoule_policy::toolchains_of(&file.toolchains)?)
    }

    /// Makes each pack ready on this machine: kept already, or installed by the install world and
    /// locked beside a policy that is a file ([`Packs::ensure`]).
    pub fn ensure_packs(
        &self,
        refs: &[PackRef],
        source: &Source,
        progress: &dyn Fn(Event<'_>),
    ) -> Result<Vec<ReadyPack>, VmError> {
        let packs =
            Packs::new(self.locations().toolchains_dir()).with_interrupt(self.interrupted.clone());
        let lock = source.lock();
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
                    &ampoule_carboy::CarboyWriter,
                    &say,
                )
            })
            .collect::<Result<_, _>>()?)
    }

    /// Everything a sandbox session over the project in `dir` needs before it opens: the
    /// workspace of `dir` (which must exist: making one, and asking about it, is the caller's), the
    /// policy `file` checked against the sandbox's rules with the workspace's secrets, the session's
    /// `tier` ([`TierChoice::Auto`] for the core's choice, ADR kk9u), the world's root (potion's
    /// userland pack where the belljar tier may be taken, else the base image, fetched when the
    /// machine has none), the runner, the receipt key, and the packs made ready. Packs are
    /// installed last, so a request that fails for another reason installs nothing.
    pub fn prepare(
        &self,
        dir: &Path,
        file: PolicyFile,
        source: &Source,
        tier: TierChoice,
        progress: &dyn Fn(Event<'_>),
    ) -> Result<Prepared, VmError> {
        let packs = self.packs(&file)?;
        let project = std::fs::canonicalize(dir).map_err(ampoule_data::DataError::Io)?;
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
        let image = self.locations().image_dir(&policy.image_digest)?;
        // Where the belljar tier is offered, a world's root is potion's userland pack, read in
        // place, and the guest image is needed only if the microVM is named ([`Vm::open`]).
        let root = if !self.belljar_offered() || tier == TierChoice::Only(Tier::MicroVm) {
            None
        } else if self.install_root {
            Some(self.install_root_of(progress)?)
        } else {
            self.root_pack(progress)?.map(Root::Pack)
        };
        if root.is_none() {
            ensure_image(&image, &policy.image_digest, progress)?;
        }
        // The key is read, or made, now, so a key that cannot be used costs no run.
        self.secrets.receipt_key()?;
        let mut ready = self.ensure_packs(&packs, source, progress)?;
        let root_image = match root {
            Some(Root::Pack(pack)) => {
                let image = RootImage {
                    image: pack.image.clone(),
                    image_digest: pack.image_digest.clone(),
                };
                ready.push(pack);
                Some(image)
            }
            Some(Root::Bootstrap(image)) => Some(image),
            None => None,
        };
        let check = Packs::new(self.locations().toolchains_dir()).check_in_background(&ready);
        ready.truncate(packs.len());
        let toolchains = ready.iter().map(ReadyPack::mount).collect();
        Ok(Prepared {
            request: Request {
                source: project,
                image,
                image_digest: policy.image_digest,
                grants: policy.grants,
                rules: policy.rules,
                memory_mib: policy.memory_mib,
                cpus: policy.cpus,
                review: policy.review,
                toolchains,
                ports: policy.ports,
                proxy_port: policy.proxy_port,
                sockets: policy.sockets,
                tier,
                terminal: false,
                layer: false,
                root_image,
            },
            workspace,
            check,
            source: source.name(),
            layers: None,
        })
    }

    /// Whether the belljar tier is offered here: a system with a belljar platform, and its runner
    /// there.
    fn belljar_offered(&self) -> bool {
        BELLJAR_PLATFORM
            && self
                .belljar_runner
                .as_ref()
                .is_some_and(|runner| runner.is_file())
    }

    /// potion's userland pack, the root of a world on the belljar tier: kept already, or built by
    /// the install world. It is locked in ampoule's own lock, [`ROOT_LOCK`] in the packs' folder,
    /// not beside the policy, which names only the toolchains it asks for. A pack this machine does
    /// not keep, with no install world to build it, leaves the guest image as the root.
    fn root_pack(&self, progress: &dyn Fn(Event<'_>)) -> Result<Option<ReadyPack>, VmError> {
        let reference = PackRef::parse(&format!("userland@{}", ampoule_potion::USERLAND_VERSION))?;
        let folder = self.locations().toolchains_dir();
        let lock = folder.join(ROOT_LOCK);
        let packs = Packs::new(folder).with_interrupt(self.interrupted.clone());
        let world = self
            .install_world
            .as_deref()
            .map(|world| world as &dyn InstallWorld);
        let say = |line: &str| progress(Event::Pack(line));
        match packs.ensure(
            &reference,
            Some(&lock),
            world,
            &ampoule_carboy::CarboyWriter,
            &say,
        ) {
            Ok(ready) => Ok(Some(ready)),
            Err(ampoule_potion::PackError::NoInstallWorld { .. }) => Ok(None),
            Err(ampoule_potion::PackError::Interrupted) => {
                Err(ampoule_potion::PackError::Interrupted.into())
            }
            // A root that cannot be built, as with no network, leaves the guest image the root.
            Err(error) => {
                say(&format!(
                    "{reference} could not be made ({error}); the guest image is the root"
                ));
                Ok(None)
            }
        }
    }

    /// The root of an install world's session: the userland pack this machine keeps, else potion's
    /// bootstrap root, written once for this sandbox. A bootstrap that cannot be written, as with
    /// no network, is `sandbox_unavailable`, with potion's code as its cause.
    fn install_root_of(&self, progress: &dyn Fn(Event<'_>)) -> Result<Root, VmError> {
        let reference = PackRef::parse(&format!("userland@{}", ampoule_potion::USERLAND_VERSION))?;
        let folder = self.locations().toolchains_dir();
        let lock = folder.join(ROOT_LOCK);
        let packs = Packs::new(folder).with_interrupt(self.interrupted.clone());
        let say = |line: &str| progress(Event::Pack(line));
        match packs.ensure(
            &reference,
            Some(&lock),
            None,
            &ampoule_carboy::CarboyWriter,
            &say,
        ) {
            Ok(ready) => return Ok(Root::Pack(ready)),
            Err(ampoule_potion::PackError::NoInstallWorld { .. }) => {}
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
        } = prepared;
        let locations = self.locations();
        // The belljar tier is offered where belljar has a platform and its runner is there; a
        // request that names it otherwise is told which.
        let belljar_runner = self
            .belljar_runner
            .as_ref()
            .filter(|runner| BELLJAR_PLATFORM && runner.is_file());
        if let (TierChoice::Only(Tier::Belljar), None) = (request.tier, belljar_runner) {
            if !BELLJAR_PLATFORM {
                return Err(SandboxError::SandboxUnsupported {
                    reason: "belljar runs on macOS on Apple silicon",
                }
                .into());
            }
            let path = self.belljar_runner.clone().unwrap_or_default();
            return Err(SandboxError::SandboxUnavailable {
                missing: format!("the runner {}", path.display()),
                source: io::Error::from(io::ErrorKind::NotFound),
            }
            .into());
        }
        // The microVM's runner, and its guest image, are needed only when the core takes the
        // microVM.
        let tier = ampoule_sandbox::choose_tier(&request, belljar_runner.is_some())?;
        if tier == Tier::MicroVm && !self.runner.is_file() {
            return Err(SandboxError::SandboxUnavailable {
                missing: format!("the runner {}", self.runner.display()),
                source: io::Error::from(io::ErrorKind::NotFound),
            }
            .into());
        }
        if tier == Tier::MicroVm || request.root_image.is_none() {
            ensure_image(&request.image, &request.image_digest, &|_| {})?;
        }
        let hold = locations.hold(&workspace)?;
        // The project is not copied: the guest reads it through a layer. Only the guest's
        // image, which is small, is cloned for each run.
        let copies = locations.copies_dir(&workspace)?;
        let cloner =
            LayerCloner::new(layers.as_ref().unwrap_or(&copies)).with_kept(locations.kept_dir());
        let image_cloner = DiskCloner::new(&copies);
        let store = self.kept();
        let folder = std::env::temp_dir();
        let egress = RelayEgress::new(folder.join("ampoule-relays"));
        let machine = KrunMachine::new(
            Box::new(System::new(self.interrupted.clone())),
            self.runner.clone(),
        )
        .with_socket_folder(folder.clone());
        let belljar = belljar_runner.map(|runner| {
            ampoule_belljar::BelljarMachine::new(
                Box::new(System::new(self.interrupted.clone())),
                runner.clone(),
            )
            .with_socket_folder(folder)
        });
        // A read-only grant of many small files is given as a disk, written in a folder
        // of the workspace that only the user can read, and removed as the run ends.
        let writer = ampoule_carboy::CarboyWriter;
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &ampoule_image::StampedImages,
            ampoule_agent::BUILD,
        )
        .with_image_cloner(&image_cloner)
        .with_interrupt(self.interrupted.clone())
        .with_disks(&writer, locations.disks_dir(&workspace)?);
        let sandbox = match &belljar {
            Some(machine) => sandbox.with_belljar(BelljarPorts {
                machine,
                expected_build: ampoule_belljar::build(),
            }),
            None => sandbox,
        };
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
        })
    }

    /// A run's receipt in its JSON form, its boundary log sealed with this user's key, read from
    /// the secret store once.
    pub fn receipt_json(&self, receipt: &ampoule_sandbox::Receipt) -> Result<Json, VmError> {
        let key = self.secrets.receipt_key()?;
        Ok(ampoule_receipt::receipt_json(receipt, &key)?)
    }

    /// The signature of a receipt in its JSON form, with this user's key, read from the
    /// secret store once.
    pub fn sign(&self, receipt: &Json) -> Result<Json, VmError> {
        Ok(self.secrets.receipt_key()?.sign(receipt)?)
    }
}

impl Prepared {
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
    pub fn add_channel(&mut self, listener: &ampoule_channel::Listener, port: u16) {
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

/// Makes the guest image `digest` ready at `image`: there already, or fetched ([`fetch_image`]).
/// Writes potion's bootstrap root in a new folder of the system's temporary folder, removed on a
/// failure and when the [`Bootstrap`] is dropped.
fn write_bootstrap(fetch: &dyn ampoule_potion::bootstrap::Fetch) -> Result<Bootstrap, VmError> {
    let unavailable = |detail: String, code: &'static str| {
        VmError::Sandbox(SandboxError::SandboxUnavailable {
            missing: format!("potion's bootstrap root, the first root of an install: {detail}"),
            source: io::Error::other(code),
        })
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let folder =
        std::env::temp_dir().join(format!("ampoule-bootstrap-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&folder).map_err(|e| unavailable(e.to_string(), "bootstrap_io"))?;
    // Made first, so a failure below removes the folder as it is dropped.
    let mut bootstrap = Bootstrap {
        folder,
        root: RootImage {
            image: PathBuf::new(),
            image_digest: String::new(),
        },
    };
    let written = ampoule_potion::bootstrap::write_bootstrap(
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

fn ensure_image(image: &Path, digest: &str, progress: &dyn Fn(Event<'_>)) -> Result<(), VmError> {
    if !image.is_dir() {
        fetch_image(image, digest, progress)?;
    }
    if !image.is_dir() {
        return Err(SandboxError::SandboxUnavailable {
            missing: missing_image(image, digest),
            source: io::Error::from(io::ErrorKind::NotFound),
        }
        .into());
    }
    Ok(())
}

/// What is missing when the machine has no image `digest` at `image`: said with the image this
/// build pins when the policy names another, which no first use fetches.
fn missing_image(image: &Path, digest: &str) -> String {
    match ampoule_policy::base_image_digest(std::env::consts::ARCH) {
        Some(pinned) if pinned != digest => format!(
            "the guest image {}, which the policy names; this build pins {pinned}",
            image.display()
        ),
        _ => format!("the guest image {}", image.display()),
    }
}

/// Fetches the base image this build pins, when the policy names it and this machine does not have
/// it: its archive from the lock's URL, checked against the lock's SHA-256, unpacked, and its tree
/// checked against its digest ([`ampoule_image::fetch_image`]). Another image is not fetched: the
/// caller then finds it missing.
fn fetch_image(image: &Path, digest: &str, progress: &dyn Fn(Event<'_>)) -> Result<(), VmError> {
    let Some(asset) = ampoule_policy::base_image_asset(std::env::consts::ARCH) else {
        return Ok(());
    };
    if asset.digest != digest {
        return Ok(());
    }
    let say = |line: &str| progress(Event::Image(line));
    let archive = ampoule_image::Archive {
        url: asset.url.clone(),
        sha256: asset.sha256.clone(),
    };
    ampoule_image::fetch_image(
        &archive,
        digest,
        image,
        &ampoule_download::HttpDownload::new(),
        &say,
    )
    .map_err(|error| match error {
        ampoule_image::FetchError::Mismatch {
            expected, found, ..
        } => VmError::Sandbox(SandboxError::ImageMismatch { expected, found }),
        other => VmError::Sandbox(SandboxError::SandboxUnavailable {
            missing: format!(
                "the guest image {}: it could not be fetched ({other})",
                image.display()
            ),
            source: io::Error::other(other.code()),
        }),
    })
}

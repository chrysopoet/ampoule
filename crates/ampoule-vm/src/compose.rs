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
use ampoule_relay::RelayEgress;
use ampoule_sandbox::{
    Access, Changes, Error as SandboxError, Grant, HostSocket, KeptId, Request, Run, Sandbox,
    Session,
};
use ampoule_toolchain::{Pack, PackCheck};
use sequester_process::System;
use serde_json::Value as Json;

use crate::{Secrets, VmError};

/// A step of [`Vm::prepare`] that takes time, for a caller to show: each is one line of progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<'a> {
    /// The base image is being fetched.
    Image(&'a str),
    /// A toolchain pack is being fetched.
    Pack(&'a str),
}

/// The VM sandbox on this machine: where ampoule keeps its data and its secrets, the runner that
/// boots a guest, and the flag that interrupts a command.
pub struct Vm {
    secrets: Secrets,
    runner: PathBuf,
    interrupted: Arc<AtomicBool>,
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
            interrupted,
        }
    }

    /// The VM sandbox as the command finds it: this user's locations, this system's secret store,
    /// and the runner beside the running program.
    pub fn here(interrupted: Arc<AtomicBool>) -> Result<Vm, VmError> {
        let secrets = Secrets::here()?;
        let exe = std::env::current_exe().map_err(ampoule_data::DataError::Io)?;
        Ok(Vm::new(
            secrets,
            ampoule_data::runner_beside(&exe),
            interrupted,
        ))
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

    /// The catalog's packs for the policy's `toolchains`, with the lock beside a policy that is a
    /// file. Nothing is fetched, so a pack the catalog does not have is refused before
    /// anything is made.
    pub fn packs(&self, file: &PolicyFile, source: &Source) -> Result<Vec<Pack>, VmError> {
        let refs = ampoule_policy::toolchains_of(&file.toolchains)?;
        if refs.is_empty() {
            return Ok(vec![]);
        }
        let shipped = ampoule_toolchain::Catalog::builtin()?;
        let catalog = match source.lock() {
            Some(path) => shipped.with_lock(&ampoule_toolchain::read_lock(&path)?)?,
            None => shipped,
        };
        let arch = std::env::consts::ARCH;
        Ok(refs
            .iter()
            .map(|reference| catalog.find(reference, arch).cloned())
            .collect::<Result<_, _>>()?)
    }

    /// Everything a sandbox session over the project in `dir` needs before it opens: the
    /// workspace of `dir` (which must exist: making one, and asking about it, is the caller's), the
    /// policy `file` checked against the sandbox's rules with the workspace's secrets, the base
    /// image fetched when the machine has none, the runner, the receipt key, and the packs fetched.
    /// Packs are fetched last, so a request that fails for another reason downloads nothing.
    pub fn prepare(
        &self,
        dir: &Path,
        file: PolicyFile,
        source: &Source,
        progress: &dyn Fn(Event<'_>),
    ) -> Result<Prepared, VmError> {
        let packs = self.packs(&file, source)?;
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
        if !image.is_dir() {
            fetch_image(&image, &policy.image_digest, progress)?;
        }
        if !image.is_dir() {
            return Err(SandboxError::SandboxUnavailable {
                missing: missing_image(&image, &policy.image_digest),
                source: io::Error::from(io::ErrorKind::NotFound),
            }
            .into());
        }
        if !self.runner.is_file() {
            return Err(SandboxError::SandboxUnavailable {
                missing: format!("the runner {}", self.runner.display()),
                source: io::Error::from(io::ErrorKind::NotFound),
            }
            .into());
        }
        // The key is read, or made, now, so a key that cannot be used costs no run.
        self.secrets.receipt_key()?;
        let (toolchains, check) =
            ensure_packs(self.locations(), &packs, progress, self.interrupted.clone())?;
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
            },
            workspace,
            check,
            source: source.name(),
            layers: None,
        })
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
        .with_socket_folder(folder);
        // A read-only grant of many small files is given as a disk, written in a folder
        // of the workspace that only the user can read, and removed as the run ends.
        let writer = ampoule_erofs::ErofsWriter;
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

    /// Makes the session's layer, the folder that holds what the command writes, in `dir` in place
    /// of the workspace's copies folder. `dir` must exist. What the command writes lands on `dir`'s
    /// file system, so it tells apart names that differ only in case exactly when that file system
    /// does: a caller whose folder is on a case-sensitive volume puts `dir` on that volume too.
    pub fn place_layer_in(&mut self, dir: impl Into<PathBuf>) {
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

/// Each pack fetched, if this machine does not have it yet; the check of the packs runs beside the
/// boot, and is waited for before the first command.
fn ensure_packs(
    locations: &Locations,
    packs: &[Pack],
    progress: &dyn Fn(Event<'_>),
    interrupted: Arc<AtomicBool>,
) -> Result<(Vec<ampoule_sandbox::PackMount>, PackCheck), VmError> {
    let store =
        ampoule_toolchain::Store::new(locations.toolchains_dir()).with_interrupt(interrupted);
    let download = ampoule_download::HttpDownload::new();
    let say = |line: &str| progress(Event::Pack(line));
    let mounts = packs
        .iter()
        .map(|pack| {
            let image = store.fetch_missing(pack, &download, &ampoule_erofs::ErofsWriter, &say)?;
            Ok(ampoule_sandbox::PackMount {
                tool: pack.tool.clone(),
                version: pack.version.clone(),
                digest: pack.tree.clone(),
                image: image.path,
                image_digest: image.digest,
                resolved: pack.resolved,
            })
        })
        .collect::<Result<Vec<_>, VmError>>()?;
    let check = store.check_in_background(packs);
    Ok((mounts, check))
}

/// Fetches the base image this build pins, when the policy names it and this machine does not have
/// it: its archive from the lock's URL, checked against the lock's SHA-256, unpacked,
/// and its tree checked against its digest, through the same mechanism as a toolchain pack. Another
/// image is not fetched: the caller then finds it missing.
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

fn fetch_image(image: &Path, digest: &str, progress: &dyn Fn(Event<'_>)) -> Result<(), VmError> {
    let Some(asset) = ampoule_policy::base_image_asset(std::env::consts::ARCH) else {
        return Ok(());
    };
    if asset.digest != digest {
        return Ok(());
    }
    let say = |line: &str| progress(Event::Image(line));
    let part = ampoule_toolchain::Part {
        layout: ampoule_toolchain::Layout::Root,
        url: asset.url.clone(),
        sha256: asset.sha256.clone(),
    };
    ampoule_toolchain::fetch_into(
        &[part],
        &[],
        digest,
        image,
        &ampoule_download::HttpDownload::new(),
        &|_| Ok(()),
        &say,
    )
    .map_err(|error| match error {
        ampoule_toolchain::ToolchainError::Mismatch {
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

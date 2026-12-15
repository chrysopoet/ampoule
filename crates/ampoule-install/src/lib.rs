//! potion's install world on ampoule's VM sandbox (ADR 34ff): a
//! pack's installer runs in a VM whose network reaches only the installer's hosts, and what it
//! wrote is given back to the caller's folder.
#![warn(missing_docs)]
#![cfg(unix)]

use std::ffi::OsString;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ampoule_policy::PolicyFile;
use ampoule_sandbox::{
    Error as SandboxError, GuestCommand, GuestExit, HostRule, NetworkSection, Tier, TierChoice,
};
use ampoule_vm::{Vm, VmError};
use potion::{InstallError, InstallWorld, Plan};

/// The install world on this machine: ampoule's VM sandbox, with a time limit for each plan.
pub struct VmInstallWorld {
    vm: Vm,
    timeout: Duration,
}

impl VmInstallWorld {
    /// The install world over `vm`, stopping each plan at `timeout`. Its worlds root in the guest
    /// image ([`Vm::with_image_root`]).
    pub fn new(vm: Vm, timeout: Duration) -> VmInstallWorld {
        // A plan runs busybox's tools, which only the guest image holds.
        VmInstallWorld {
            vm: vm.with_image_root(),
            timeout,
        }
    }

    /// The install world on this machine, with its runner found beside the running program.
    pub fn here(timeout: Duration) -> Result<VmInstallWorld, InstallError> {
        let vm = Vm::here(Arc::new(AtomicBool::new(false))).map_err(unavailable)?;
        Ok(VmInstallWorld::new(vm, timeout))
    }
}

fn unavailable(e: VmError) -> InstallError {
    InstallError::Unavailable {
        detail: e.to_string(),
    }
}

/// How a run of the plan on one tier failed: as an install fails, or on a system call the belljar
/// tier does not answer, which the microVM may run.
enum Run {
    Install(InstallError),
    TierUnsupported,
}

impl From<InstallError> for Run {
    fn from(error: InstallError) -> Run {
        Run::Install(error)
    }
}

impl Run {
    fn into_install(self) -> InstallError {
        match self {
            Run::Install(error) => error,
            Run::TierUnsupported => InstallError::Unavailable {
                detail: "the microVM refused a system call as the belljar tier does".to_string(),
            },
        }
    }
}

fn sandbox(e: SandboxError) -> InstallError {
    InstallError::Unavailable {
        detail: e.to_string(),
    }
}

/// The policy a plan runs under: the default policy for this machine, whose `hosts` are the plan's
/// hosts and nothing else, with no grant, secret, socket, port or pack. Each host must be one name,
/// allowed exactly: a pattern such as `*.example.com` or `*`, or a name that is not a host, is
/// `Unavailable` before anything is made, so a plan never widens its world beyond the hosts it names.
pub fn policy_for(plan: &Plan) -> Result<PolicyFile, InstallError> {
    let mut hosts = Vec::with_capacity(plan.hosts.len());
    for text in &plan.hosts {
        match HostRule::new(text) {
            Ok(rule) if rule.is_name() => hosts.push(rule),
            _ => {
                return Err(InstallError::Unavailable {
                    detail: format!("the plan names {text:?}, which is not one host name"),
                })
            }
        }
    }
    let mut file = ampoule_policy::default_file(std::env::consts::ARCH, 4).map_err(sandbox)?;
    file.network = NetworkSection::new(hosts, vec![]).map_err(|e| sandbox(e.into()))?;
    Ok(file)
}

/// The folder of the session's layer, what the program writes: beside the install's folder, on its
/// file system, so the program's writes tell names apart exactly when that folder does. On macOS a
/// folder on a case-sensitive volume then holds a pack whose names differ only in case, as Linux's
/// headers and Python's terminfo do. Made for the owner only, and removed when dropped.
struct LayerFolder {
    path: PathBuf,
}

impl LayerFolder {
    /// The folder beside `into`. When it is on another file system than `into` (`into` is the root
    /// of its volume) and only `into` tells names apart, it is `Unavailable`, before anything runs:
    /// the program's writes would lose names that `into` could hold.
    fn beside(into: &Path) -> Result<LayerFolder, InstallError> {
        let unavailable = |what: &str, e: std::io::Error| InstallError::Unavailable {
            detail: format!("{what}: {e}"),
        };
        let into = std::fs::canonicalize(into).map_err(|e| unavailable("the folder", e))?;
        let (Some(parent), Some(name)) = (into.parent(), into.file_name()) else {
            return Err(InstallError::Unavailable {
                detail: "the folder is the root of the file system".to_string(),
            });
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = parent.join(format!(
            ".{}.ampoule-layer-{}-{stamp}",
            name.to_string_lossy(),
            std::process::id()
        ));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| unavailable("the folder beside it for the install's writes", e))?;
        let folder = LayerFolder { path };
        let device = |dir: &Path| std::fs::metadata(dir).map(|m| m.dev());
        let same = device(&into).map_err(|e| unavailable("the folder", e))?
            == device(&folder.path).map_err(|e| unavailable("the layer's folder", e))?;
        if !same
            && tells_case_apart(&into).map_err(|e| unavailable("the folder", e))?
            && !tells_case_apart(&folder.path).map_err(|e| unavailable("the layer's folder", e))?
        {
            return Err(InstallError::Unavailable {
                detail: format!(
                    "{} tells apart names that differ only in case, and the folder beside it, \
                     where the install's writes go, does not",
                    into.display()
                ),
            });
        }
        Ok(folder)
    }
}

impl Drop for LayerFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Whether `dir`'s file system tells apart two names that differ only in case: a file is made, and
/// looked for under its name in upper case, then removed.
fn tells_case_apart(dir: &Path) -> std::io::Result<bool> {
    let name = format!(".ampoule-case-{}", std::process::id());
    let path = dir.join(&name);
    std::fs::write(&path, b"")?;
    let other = std::fs::symlink_metadata(dir.join(name.to_uppercase()));
    std::fs::remove_file(&path)?;
    match other {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// A workspace the install made for its folder, deleted when the install ends, whatever its outcome.
/// Dropped without [`MadeWorkspace::delete`], as when a run panics, it deletes the workspace all the
/// same and ignores a failure, which nobody is left to hear.
struct MadeWorkspace<'a> {
    locations: &'a ampoule_data::Locations,
    workspace: Option<ampoule_data::Workspace>,
}

impl MadeWorkspace<'_> {
    fn delete(mut self) -> Result<(), InstallError> {
        let Some(workspace) = self.workspace.take() else {
            return Ok(());
        };
        self.locations
            .delete_workspace(&workspace)
            .map_err(|e| InstallError::Unavailable {
                detail: format!(
                    "the workspace {} made for the install could not be deleted: {e}",
                    workspace.name.as_str()
                ),
            })
    }
}

impl Drop for MadeWorkspace<'_> {
    fn drop(&mut self) {
        if let Some(workspace) = self.workspace.take() {
            let _ = self.locations.delete_workspace(&workspace);
        }
    }
}

impl InstallWorld for VmInstallWorld {
    /// Runs the plan in one VM session over `into`, under [`policy_for`] the plan. What the program
    /// writes is kept beside `into`, on its file system, until it is applied, so it tells apart
    /// names that differ only in case exactly when `into` does. The folder is made a workspace for the run when
    /// it is in none, and that workspace is deleted as the install ends, failed or not, so an
    /// install leaves none behind. When the install failed, its own error is returned; when it
    /// passed and the workspace cannot be deleted, that is `Unavailable`.
    fn install(&self, plan: &Plan, into: &Path) -> Result<(), InstallError> {
        if plan.arch != std::env::consts::ARCH {
            return Err(InstallError::Unavailable {
                detail: format!(
                    "the plan is for {}, and this machine is {}",
                    plan.arch,
                    std::env::consts::ARCH
                ),
            });
        }
        let file = policy_for(plan)?;
        let layer = LayerFolder::beside(into)?;
        let locations = self.vm.locations();
        let (workspace, created) =
            locations
                .locate_or_create_workspace(into)
                .map_err(|e| InstallError::Unavailable {
                    detail: e.to_string(),
                })?;
        let made = MadeWorkspace {
            locations,
            workspace: created.then_some(workspace),
        };
        // A program that makes a system call the belljar tier does not answer is run again on the
        // microVM, as a caller that knows it names the microVM (ADR kk9u).
        let outcome = match self.run(plan, into, file.clone(), &layer.path, TierChoice::Auto) {
            Err(Run::TierUnsupported) => self
                .run(
                    plan,
                    into,
                    file,
                    &layer.path,
                    TierChoice::Only(Tier::MicroVm),
                )
                .map_err(Run::into_install),
            other => other.map_err(Run::into_install),
        };
        let deleted = made.delete();
        drop(layer);
        outcome.and(deleted)
    }
}

impl VmInstallWorld {
    /// The plan's program in one VM session over `into`, which is in a workspace; the changes of a
    /// run that exits 0 applied to it. The session and its run are over when this returns, so the
    /// workspace is no longer held.
    fn run(
        &self,
        plan: &Plan,
        into: &Path,
        file: PolicyFile,
        layer: &Path,
        tier: TierChoice,
    ) -> Result<(), Run> {
        let source = ampoule_policy::Source::Default;
        let mut prepared = self
            .vm
            .prepare(into, file, &source, tier, &|_| {})
            .map_err(unavailable)?;
        prepared.place_layer_in(layer);
        let mut session = self.vm.open(prepared).map_err(unavailable)?;
        let mut command = GuestCommand::new(plan.program.iter().map(OsString::from));
        command.timeout = Some(self.timeout);
        let outcome = match session.session().exec(command) {
            Ok(outcome) => outcome,
            Err(SandboxError::TierUnsupported { .. }) => return Err(Run::TierUnsupported),
            Err(error) => return Err(sandbox(error).into()),
        };
        let mut run = session.finish().map_err(unavailable)?;
        if run
            .receipt
            .decisions
            .iter()
            .any(|decision| !decision.allowed)
        {
            return Err(InstallError::Refused.into());
        }
        let failed = match outcome.exit {
            GuestExit::Code(0) => None,
            GuestExit::Code(exit) => Some(InstallError::failed(exit, &outcome.stderr)),
            GuestExit::Signal(signal) => Some(InstallError::failed(128 + signal, &outcome.stderr)),
            GuestExit::TimedOut => Some(InstallError::TimedOut),
            GuestExit::Interrupted => Some(InstallError::Unavailable {
                detail: "the install was interrupted".to_string(),
            }),
            GuestExit::NotStarted(_) => Some(InstallError::Unavailable {
                detail: "the program did not start".to_string(),
            }),
        };
        if let Some(error) = failed {
            return Err(error.into());
        }
        run.apply().map_err(sandbox)?;
        Ok(())
    }
}

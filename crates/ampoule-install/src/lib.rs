//! potion's install world on ampoule's VM sandbox (ADR 34ff): a
//! pack's installer runs in a VM whose network reaches only the installer's hosts, and what it
//! wrote is given back to the caller's folder.
#![warn(missing_docs)]
#![cfg(unix)]

use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ampoule_sandbox::{Error as SandboxError, GuestCommand, GuestExit};
use ampoule_vm::{Vm, VmError};
use potion::{InstallError, InstallWorld, Plan};

/// The install world on this machine: ampoule's VM sandbox, with a time limit for each plan.
pub struct VmInstallWorld {
    vm: Vm,
    timeout: Duration,
}

impl VmInstallWorld {
    /// The install world over `vm`, stopping each plan at `timeout`.
    pub fn new(vm: Vm, timeout: Duration) -> VmInstallWorld {
        VmInstallWorld { vm, timeout }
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

fn sandbox(e: SandboxError) -> InstallError {
    InstallError::Unavailable {
        detail: e.to_string(),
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
    /// Runs the plan in one VM session over `into`. The folder is made a workspace for the run when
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
        let outcome = self.run(plan, into);
        let deleted = made.delete();
        outcome.and(deleted)
    }
}

impl VmInstallWorld {
    /// The plan's program in one VM session over `into`, which is in a workspace; the changes of a
    /// run that exits 0 applied to it. The session and its run are over when this returns, so the
    /// workspace is no longer held.
    fn run(&self, plan: &Plan, into: &Path) -> Result<(), InstallError> {
        let mut file = ampoule_policy::default_file(std::env::consts::ARCH, 4).map_err(sandbox)?;
        file.hosts = plan.hosts.clone();
        let source = ampoule_policy::Source::Default;
        let prepared = self
            .vm
            .prepare(into, file, &source, &|_| {})
            .map_err(unavailable)?;
        let mut session = self.vm.open(prepared).map_err(unavailable)?;
        let mut command = GuestCommand::new(plan.program.iter().map(OsString::from));
        command.timeout = Some(self.timeout);
        let outcome = session.session().exec(command).map_err(sandbox)?;
        let mut run = session.finish().map_err(unavailable)?;
        if run
            .receipt
            .decisions
            .iter()
            .any(|decision| !decision.allowed)
        {
            return Err(InstallError::Refused);
        }
        match outcome.exit {
            GuestExit::Code(0) => {}
            GuestExit::Code(exit) => return Err(InstallError::Failed { exit }),
            GuestExit::Signal(signal) => return Err(InstallError::Failed { exit: 128 + signal }),
            GuestExit::TimedOut => return Err(InstallError::TimedOut),
            GuestExit::Interrupted => {
                return Err(InstallError::Unavailable {
                    detail: "the install was interrupted".to_string(),
                })
            }
            GuestExit::NotStarted(_) => {
                return Err(InstallError::Unavailable {
                    detail: "the program did not start".to_string(),
                })
            }
        }
        run.apply().map_err(sandbox)?;
        Ok(())
    }
}

//! The one call that runs a command in a sandbox (ADR 0005, ADR 0008, ADR 0011): clone the workspace
//! and the image, check the image, relay, boot, check, run, stop, record. Every failure after the
//! clone discards the copies and closes the relay.

use std::path::{Path, PathBuf};

use crate::{
    boot_checked, Cloner, Decision, Egress, EgressRules, Error, Grant, GuestCommand, GuestOutcome,
    Images, Machine, Receipt, Workspace, World,
};

/// The folder a run's workspace is mounted at in the guest, and where its command starts.
pub const WORKSPACE_GUEST_PATH: &str = "/work";

/// The ports of a run, each held by reference.
pub struct Sandbox<'a> {
    cloner: &'a dyn Cloner,
    machine: &'a dyn Machine,
    egress: &'a dyn Egress,
    images: &'a dyn Images,
    expected_build: String,
}

/// What one run is asked to do.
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
    /// The command. A run starts it in `/work` unless it names another folder.
    pub command: GuestCommand,
    /// The command's time limit, if any (see [`GuestCommand::timeout`]).
    pub timeout: Option<std::time::Duration>,
    /// The caller's interruption flag, if any (see [`GuestCommand::interrupted`]).
    pub interrupted: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

/// What a run produced. The workspace holds the command's changes until it is applied or discarded;
/// dropping the run discards them.
pub struct Run {
    /// How the command ended, and what it wrote.
    pub outcome: GuestOutcome,
    /// The record of the run.
    pub receipt: Receipt,
    /// The copy the command ran in.
    pub workspace: Box<dyn Workspace>,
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
        }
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

    /// Runs `request`, and returns the run, or the error of the step that failed.
    pub fn run(&self, request: Request) -> Result<Run, Error> {
        if request
            .grants
            .iter()
            .any(|grant| grant.guest == WORKSPACE_GUEST_PATH)
        {
            return Err(Error::PolicyInvalid(
                crate::PolicyProblem::DuplicateGuestPath(WORKSPACE_GUEST_PATH.to_string()),
            ));
        }
        let workspace = self.cloner.clone_workspace(&request.source)?;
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
        let attempt = self.execute(
            &request,
            workspace.root(),
            image.root(),
            relay.address(),
            relay.trust_anchor(),
        );
        let decisions = relay.close();
        // What the command wrote outside its grants goes with the image's clone, whatever happened.
        if let Err(error) = image.discard() {
            let _ = workspace.discard();
            return Err(error);
        }

        let fail = |workspace: Box<dyn Workspace>, error: Error| {
            let _ = workspace.discard();
            Err(error)
        };
        let (outcome, report, grants) = match attempt {
            Ok(done) => done,
            Err(error) => return fail(workspace, error),
        };
        let decisions: Vec<Decision> = match decisions {
            Ok(decisions) => decisions,
            Err(error) => return fail(workspace, error),
        };
        let changeset = match workspace.changes() {
            Ok(changes) => changes,
            Err(error) => return fail(workspace, error),
        };
        let receipt = Receipt::new(
            request.image_digest,
            &grants,
            &request.rules,
            decisions,
            changeset,
            &report,
            outcome.exit,
        );
        Ok(Run {
            outcome,
            receipt,
            workspace,
        })
    }

    /// Boots the guest, runs the command, and stops the guest. Returns what the run needs for its
    /// receipt, with the grants the guest was given.
    fn execute(
        &self,
        request: &Request,
        workspace: &Path,
        image: &Path,
        relay: &Path,
        trust: Option<String>,
    ) -> Result<(GuestOutcome, crate::GuestReport, Vec<Grant>), Error> {
        let mut grants = vec![Grant {
            host: workspace.to_path_buf(),
            guest: WORKSPACE_GUEST_PATH.to_string(),
            access: crate::Access::ReadWrite,
        }];
        grants.extend(request.grants.iter().cloned());
        let world = World {
            image: image.to_path_buf(),
            image_digest: request.image_digest.clone(),
            grants: grants.clone(),
            memory_mib: request.memory_mib,
            cpus: request.cpus,
            relay: Some(relay.to_path_buf()),
            trust,
        };
        let (mut guest, report) = boot_checked(self.machine, &world, &self.expected_build)?;
        let mut command = request.command.clone();
        if command.dir.is_none() {
            command.dir = Some(WORKSPACE_GUEST_PATH.to_string());
        }
        command.timeout = request.timeout;
        command.interrupted = request.interrupted.clone();
        let outcome = guest.exec(&command);
        let stopped = guest.stop();
        let outcome = outcome?;
        stopped?;
        Ok((outcome, report, grants))
    }
}

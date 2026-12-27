//! Admission for one fixed tool in a disposable VM. The host supplies live policy.
use crate::{Prepared, Vm, VmError};
use ampoule_sandbox::{
    is_seed_path, EgressRules, GuestCommand, GuestOutcome, Host, HostRule, Receipt,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One supported operation. Never accepts shell text or a caller-selected program.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// Read one regular file relative to the workspace.
    Read(String),
    /// Create an empty, absent file in the disposable layer.
    Create(String),
    /// Fetch the root of one exact HTTP host with no credential bindings.
    Fetch(String),
}

/// Host-issued authority for one plan step. The revision covers the entire policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Grant {
    /// Unique operation in this revision.
    pub step: u64,
    /// Never reuse a generation after revocation.
    pub revision: u64,
    /// Canonical immutable workspace for the duration of dispatch.
    pub workspace: PathBuf,
    /// Exact permitted executable in the trusted root.
    pub launch: String,
    /// Exact effect and scope.
    pub action: Action,
}

fn regular(root: &Path, path: &str, create: bool) -> bool {
    if !is_seed_path(path) {
        return false;
    }
    let file = root.join(path);
    let Some(parent) = file.parent() else {
        return false;
    };
    if !parent.canonicalize().is_ok_and(|p| p == parent) {
        return false;
    }
    match file.symlink_metadata() {
        Ok(info) => !create && info.is_file() && file.canonicalize().is_ok_and(|p| p == file),
        Err(e) => create && e.kind() == std::io::ErrorKind::NotFound,
    }
}

impl Grant {
    fn valid_target(&self) -> bool {
        match &self.action {
            Action::Read(path) => regular(&self.workspace, path, false),
            Action::Create(path) => regular(&self.workspace, path, true),
            Action::Fetch(_) => true,
        }
    }

    fn command(&self, prepared: &Prepared) -> Option<GuestCommand> {
        let request = prepared.request();
        if self.workspace != request.source
            || !request
                .source
                .canonicalize()
                .is_ok_and(|p| p == self.workspace)
            || prepared.has_seeds()
            || !request.grants.is_empty()
            || !request.toolchains.is_empty()
            || !request.ports.is_empty()
            || !request.sockets.is_empty()
            || request.terminal
        {
            return None;
        }
        let offline = request.rules == EgressRules::default();
        let launch = self.launch.as_str();
        match &self.action {
            Action::Read(path) if offline && launch == "/usr/bin/cat" => {
                Some(GuestCommand::new([launch, &format!("/work/{path}")]))
            }
            Action::Create(path) if offline && launch == "/usr/bin/touch" => {
                Some(GuestCommand::new([launch, &format!("/work/{path}")]))
            }
            Action::Fetch(name) if launch == "/usr/bin/wget" => {
                let host = Host::new(name).ok()?;
                if host.as_str() != name
                    || request.rules
                        != EgressRules::new(vec![HostRule::Name(host)], vec![], vec![]).ok()?
                {
                    return None;
                }
                Some(GuestCommand::new([
                    launch,
                    "-O",
                    "-",
                    &format!("http://{name}/"),
                ]))
            }
            _ => None,
        }
    }
}

impl Vm {
    /// Check the requested grant against the live exact step before boot and dispatch.
    /// The caller owns an exclusive stable tree, a pinned trusted root and the policy
    /// lock through execution. Resolve missing or unsupported requirements to None.
    /// Refusal returns None. Never returns an apply handle.
    pub fn scoped_step(
        &self,
        prepared: Prepared,
        requested: &Grant,
        mut current: impl FnMut() -> Option<Grant>,
    ) -> Result<Option<(GuestOutcome, Receipt)>, VmError> {
        if current().as_ref() != Some(requested) {
            return Ok(None);
        }
        let Some(mut command) = requested.command(&prepared) else {
            return Ok(None);
        };
        if !requested.valid_target() {
            return Ok(None);
        }
        let mut session = self.open(prepared)?;
        if current().as_ref() != Some(requested) || !requested.valid_target() {
            return Ok(None);
        }
        command.timeout = Some(Duration::from_secs(30));
        let outcome = session.session().exec(command)?;
        let mut run = session.finish()?;
        run.workspace.delete()?;
        let source = run.receipt.policy.take().unwrap_or_default();
        run.receipt.policy = Some(format!(
            "{source}/v1/{}/{}",
            requested.revision, requested.step
        ));
        Ok(Some((outcome, run.receipt)))
    }
}

#[test]
fn scoped_paths_distinguish_regular_reads_from_new_layer_entries() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    std::fs::create_dir(root.join("src"))?;
    std::fs::write(root.join("src/file"), "original")?;
    std::os::unix::fs::symlink("src", root.join("alias"))?;
    std::os::unix::fs::symlink("absent", root.join("broken"))?;
    assert!(regular(&root, "src/file", false));
    assert!(!regular(&root, "src/file", true));
    assert!(regular(&root, "src/new", true));
    assert!(!regular(&root, "src/new", false));
    for path in [
        "",
        "/src/file",
        "src/../file",
        "alias/file",
        "alias/new",
        "broken",
        "src",
        "missing/new",
    ] {
        assert!(!regular(&root, path, true), "{path}");
        assert!(!regular(&root, path, false), "{path}");
    }
    Ok(())
}

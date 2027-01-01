//! Workspace policy commands: `poet-sandbox policy init` and `poet-sandbox policy path`.

use std::path::PathBuf;

use serde_json::json;

use crate::error::CliError;
use crate::output::Answer;

use super::{project_dir, workspace};

/// `poet-sandbox policy init`: writes the default policy, with a comment on each field, the
/// project's toolchains (locked on first use), and its registry and git hosts and a git token
/// proposed but commented out, as the workspace's policy. Refused when one is there.
pub fn policy_init(dir: Option<PathBuf>, init: bool) -> Result<Answer, CliError> {
    let source = project_dir(dir)?;
    let locations = poet_sandbox_data::Locations::here()?;
    let workspace = workspace(&locations, &source, init)?;
    let path = locations.policy_file(&workspace)?;
    let proposal = poet_sandbox_vm::init_policy(&path, &source)?;
    let text = format!("{}\n", path.display());
    for d in &proposal.toolchains {
        let how = if d.pinned { ", which pins it" } else { "" };
        eprintln!("poet-sandbox: {} (from {}{how})", d.reference(), d.file);
    }
    let remote = proposal.git_remote.as_ref();
    for h in &proposal.hosts {
        eprintln!(
            "poet-sandbox: proposed host {} ({})",
            h.host.as_str(),
            h.note(remote)
        );
    }
    if let Some(port) = remote.and_then(|r| r.port_not_carried) {
        eprintln!("poet-sandbox: the git remote is on port {port}, which the relay does not carry");
    }
    if let Some(url) = remote.and_then(|r| r.https_url.as_deref()) {
        eprintln!(
            "poet-sandbox: the git remote is not carried by the relay; in the guest use {url}"
        );
    }
    if !proposal.hosts.is_empty() {
        eprintln!(
            "poet-sandbox: the proposed hosts are not allowed: remove the # of `hosts` in {} to allow them",
            path.display()
        );
    }
    for g in &proposal.grants {
        eprintln!(
            "poet-sandbox: proposed read-only folder {} at {} (path dependency {})",
            g.host.display(),
            g.guest,
            g.dependency.escape_debug()
        );
    }
    for host in &proposal.grants_left_out {
        eprintln!(
            "poet-sandbox: no folder is proposed for {}: its place in the guest is not allowed or is taken",
            host.display().to_string().escape_debug()
        );
    }
    if !proposal.grants.is_empty() {
        eprintln!(
            "poet-sandbox: the proposed folders are not granted: remove the # of a `[[grants]]` block in {} to grant it",
            path.display()
        );
    }
    Ok(Answer {
        exit: 0,
        text,
        report: None,
        json: json!({
            "path": path.display().to_string(),
            "exists": true,
            "toolchains": proposal.toolchains.iter().map(|d| json!({
                "toolchain": d.reference(),
                "file": d.file,
                "pinned": d.pinned,
            })).collect::<Vec<_>>(),
            "hosts": proposal.hosts.iter().map(|h| json!({
                "host": h.host.as_str(),
                "reason": match &h.reason {
                    poet_sandbox_vm::HostReason::Registry { .. } => "registry",
                    poet_sandbox_vm::HostReason::GitRemote => "git_remote",
                },
                "tool": match &h.reason {
                    poet_sandbox_vm::HostReason::Registry { tool, .. } => Some(tool.as_str()),
                    poet_sandbox_vm::HostReason::GitRemote => None,
                },
                "file": match &h.reason {
                    poet_sandbox_vm::HostReason::Registry { file, .. } => Some(file.as_str()),
                    poet_sandbox_vm::HostReason::GitRemote => None,
                },
            })).collect::<Vec<_>>(),
            "secrets": proposal.secrets.iter().map(|s| json!({
                "name": s.name,
                "hosts": s.hosts.iter().map(|h| h.as_str()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "grants": proposal.grants.iter().map(|g| json!({
                "host": g.host.display().to_string(),
                "guest": g.guest,
                "dependency": g.dependency,
            })).collect::<Vec<_>>(),
            "grants_left_out": proposal.grants_left_out.iter()
                .map(|h| h.display().to_string()).collect::<Vec<_>>(),
            "git_remote": remote.map(|r| json!({
                "name": r.name,
                "transport": r.transport.name(),
                "host": r.host.as_ref().map(|h| h.as_str()),
                "https_url": r.https_url,
                "port_not_carried": r.port_not_carried,
            })),
        }),
    })
}

/// `poet-sandbox policy path`: where the workspace's policy is, and whether it is there.
pub fn policy_path(dir: Option<PathBuf>) -> Result<Answer, CliError> {
    let source = project_dir(dir)?;
    let locations = poet_sandbox_data::Locations::here()?;
    let workspace = locations.workspace_of(&source)?;
    let path = locations.policy_file(&workspace)?;
    let exists = path.is_file();
    Ok(Answer {
        exit: 0,
        text: format!("{}\n", path.display()),
        report: None,
        json: json!({ "path": path.display().to_string(), "exists": exists }),
    })
}

//! Read-only project diagnostics. Neither edits policy nor resolves credentials.
use crate::{detect, propose::REGISTRIES, PolicyFile};
use poet_sandbox::Host;
use poet_sandbox_packs::core::{Kind, LockedPack};
use poet_sandbox_packs::{read_lock, PackError, PackRef};
use std::path::Path;

/// A gap to review before a build. No result grants authority to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gap {
    /// This exact project requirement is missing from policy.toolchains.
    Unselected(String),
    /// No pin for this tool, version and native architecture.
    Unlocked(String),
    /// The caller could not establish the pack's clean-image inventory.
    UnknownImage(String),
    /// The verified inventory lacks this command.
    Missing(String, &'static str),
    /// A required default registry is denied. Suggest only this exact host.
    Denied(&'static str),
    /// The caller has no evidence about whether access will be needed.
    UnknownRegistry(&'static str),
}

fn commands(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Rust => &["rustc", "cargo"],
        Kind::Userland => &["cc"],
        Kind::Node => &["node", "npm"],
        Kind::Python => &["python3"],
        Kind::Go => &["go"],
    }
}

/// Check the detected toolchains, exact policy pins and default registry hosts.
/// Supply read-only evidence keyed to the exact locked bytes and build inputs.
/// The first lookup answers whether a command is executable on the clean PATH.
/// The second answers whether this build needs a particular host (false for
/// verified cached inputs). Return None for missing or stale evidence.
pub fn check(
    project: &Path,
    policy: &PolicyFile,
    lock_path: &Path,
    mut executable: impl FnMut(&LockedPack, &str) -> Option<bool>,
    mut required: impl FnMut(&str) -> Option<bool>,
) -> Result<Vec<Gap>, PackError> {
    let lock = read_lock(lock_path)?;
    let configured = policy
        .toolchains
        .iter()
        .map(|name| PackRef::parse(name))
        .collect::<Result<Vec<_>, _>>()?;
    let mut gaps = Vec::new();
    for tool in detect(project) {
        let detected = PackRef::parse(&tool.reference())?;
        let pack = configured
            .iter()
            .find(|p| p.kind == detected.kind && (!tool.pinned || **p == detected))
            .unwrap_or(&detected);
        let name = pack.text();
        let row = lock
            .find(pack.kind, std::env::consts::ARCH)
            .filter(|row| row.version == pack.version);
        let selected = policy.toolchains.contains(&name);
        if !selected {
            gaps.push(Gap::Unselected(name.clone()));
        }
        match row {
            None => gaps.push(Gap::Unlocked(name.clone())),
            Some(row) if selected => {
                let mut unknown = false;
                for command in commands(pack.kind) {
                    match executable(row, command) {
                        Some(true) => (),
                        Some(false) => gaps.push(Gap::Missing(name.clone(), command)),
                        None => unknown = true,
                    }
                }
                if unknown {
                    gaps.push(Gap::UnknownImage(name));
                }
            }
            Some(_) => (),
        }
        if let Some((_, hosts, _)) = REGISTRIES.iter().find(|(kind, _, _)| *kind == tool.tool) {
            for host in *hosts {
                let target = Host::new(host).expect("registry table");
                if !policy
                    .network
                    .hosts()
                    .iter()
                    .any(|rule| rule.matches(&target))
                {
                    match required(host) {
                        Some(true) => gaps.push(Gap::Denied(host)),
                        Some(false) => (),
                        None => gaps.push(Gap::UnknownRegistry(host)),
                    }
                }
            }
        }
    }
    Ok(gaps)
}

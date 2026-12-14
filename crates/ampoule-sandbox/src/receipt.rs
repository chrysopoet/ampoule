//! The receipt of a run: what a run was allowed to do, what it did, and what was
//! checked before its commands ran. It holds no secret value; its signature is `ampoule-receipt`'s
//!.

use std::path::PathBuf;

use crate::{Access, Changeset, Decision, GuestExit, GuestReport, HostRule, SecretBinding};

/// How a grant reached the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantTransport {
    /// A virtio-fs share of the folder itself, live: what the host changes in it, the guest sees.
    Share,
    /// A read-only disk image written from the folder when the run started: a snapshot.
    Disk,
}

/// The grant a folder of the host was given in a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRecord {
    /// The folder on the host.
    pub host: PathBuf,
    /// Where it was mounted in the guest.
    pub guest: String,
    /// What the guest could do with it.
    pub access: Access,
    /// How it reached the guest.
    pub transport: GrantTransport,
    /// For a disk, the SHA-256 of its image: what the guest saw. A share has none.
    pub image_digest: Option<String>,
    /// For a disk, how many entries of the folder the image does not hold (sockets, devices,
    /// pipes). A share has none.
    pub skipped: u64,
}

/// What the start checks found, as the guest reported it before its command ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksRecord {
    /// The agent's build.
    pub build: String,
    /// The network interfaces the guest had (none, for a guest that passed).
    pub interfaces: Vec<String>,
    /// The host folders the guest had, with whether each was read-only.
    pub mounts: Vec<(String, bool)>,
}

/// A command of a run, and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRecord {
    /// Its arguments, as UTF-8 with invalid bytes replaced.
    pub argv: Vec<String>,
    /// How it ended.
    pub exit: GuestExit,
}

/// A toolchain pack a run mounted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainRecord {
    /// The tool.
    pub tool: String,
    /// Its version.
    pub version: String,
    /// The digest of the pack, as its lock names it.
    pub digest: String,
    /// The SHA-256 of its disk image: what the guest ran.
    pub image_digest: String,
}

/// How many changes a run left out of its review.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IgnoredCount {
    /// Paths added.
    pub added: usize,
    /// Paths changed.
    pub changed: usize,
    /// Paths deleted.
    pub deleted: usize,
}

impl IgnoredCount {
    /// The counts of `ignored`.
    pub fn of(ignored: &Changeset) -> IgnoredCount {
        IgnoredCount {
            added: ignored.added.len(),
            changed: ignored.changed.len(),
            deleted: ignored.deleted.len(),
        }
    }
}

/// The record of one run: one command, or every command of a sandbox session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// The digest of the image the guest booted, as its build states it.
    pub image_digest: String,
    /// The grants: the workspace, and the request's extra folders.
    pub grants: Vec<GrantRecord>,
    /// The host entries the policy allowed: names and patterns, as written.
    pub hosts: Vec<HostRule>,
    /// The secret bindings: names and the hosts they may go to. Never values.
    pub bindings: Vec<SecretBinding>,
    /// Every request the relay decided on, in order.
    pub decisions: Vec<Decision>,
    /// What the commands changed in the workspace, less what the project ignores: what
    /// is reviewed and applied.
    pub changeset: Changeset,
    /// How many changes were left out of the review.
    pub ignored: IgnoredCount,
    /// The toolchain packs the guest mounted, each with its digest.
    pub toolchains: Vec<ToolchainRecord>,
    /// The host ports the guest could reach.
    pub ports: Vec<u16>,
    /// The host sockets the guest could reach, each at its port.
    pub sockets: Vec<crate::HostSocket>,
    /// What the start checks found.
    pub checks: ChecksRecord,
    /// The commands, in the order they ran, each with how it ended.
    pub commands: Vec<CommandRecord>,
    /// Where the policy was read from, as the caller says: `file`, `standard_input`,
    /// `workspace` or `default`; `None` when the caller does not say.
    pub policy: Option<String>,
    /// The paths applied to the caller's folder during the session, in order.
    pub applied: Vec<crate::Change>,
    /// The paths discarded in the copy during the session, in order.
    pub discarded: Vec<crate::Change>,
    /// For a clone of a swarm, the digest of the kept state it went on from
    /// ([`crate::CloneSource::digest`]); `None` for a run or a sandbox session.
    pub clone_of: Option<String>,
}

impl Receipt {
    /// Builds the receipt of a run from the values the run used and the results it got.
    pub(crate) fn new(
        image_digest: String,
        grants: Vec<GrantRecord>,
        rules: &crate::EgressRules,
        decisions: Vec<Decision>,
        changeset: Changeset,
        report: &GuestReport,
        commands: Vec<CommandRecord>,
    ) -> Receipt {
        Receipt {
            image_digest,
            grants,
            hosts: rules.hosts().to_vec(),
            bindings: rules.bindings().to_vec(),
            decisions,
            changeset,
            checks: ChecksRecord {
                build: report.build.clone(),
                interfaces: report.interfaces.clone(),
                mounts: report
                    .mounts
                    .iter()
                    .map(|mount| (mount.path.clone(), mount.read_only))
                    .collect(),
            },
            commands,
            ignored: IgnoredCount::default(),
            toolchains: vec![],
            ports: vec![],
            sockets: vec![],
            policy: None,
            applied: vec![],
            discarded: vec![],
            clone_of: None,
        }
    }
}

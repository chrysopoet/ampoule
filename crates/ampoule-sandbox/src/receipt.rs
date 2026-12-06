//! The receipt of a run (ADR 0005, ADR 0008): what a run was allowed to do, what it did, and what was
//! checked before its commands ran. It holds no secret value; its signature is `ampoule-receipt`'s
//! (ADR 0019).

use std::path::PathBuf;

use crate::{Access, Changeset, Decision, GuestExit, GuestReport, HostRule, SecretBinding};

/// The grant a folder of the host was given in a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRecord {
    /// The folder on the host.
    pub host: PathBuf,
    /// Where it was mounted in the guest.
    pub guest: String,
    /// What the guest could do with it.
    pub access: Access,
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

/// A command of a run, and how it ended (ADR 0024).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRecord {
    /// Its arguments, as UTF-8 with invalid bytes replaced.
    pub argv: Vec<String>,
    /// How it ended.
    pub exit: GuestExit,
}

/// A toolchain pack a run mounted (ADR 0030).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainRecord {
    /// The tool.
    pub tool: String,
    /// Its version.
    pub version: String,
    /// The digest of its tree.
    pub digest: String,
    /// The SHA-256 of its disk image: what the guest ran (ADR 0043).
    pub image_digest: String,
    /// Whether its rows were resolved on this machine and pinned in a lock, and not reviewed and
    /// shipped with the build (ADR 0042): the trust in it is the vendor's checksum, taken once.
    pub resolved: bool,
}

/// How many changes a run left out of its review (ADR 0025).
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
    /// What the commands changed in the workspace, less what the project ignores (ADR 0025): what
    /// is reviewed and applied.
    pub changeset: Changeset,
    /// How many changes were left out of the review.
    pub ignored: IgnoredCount,
    /// The toolchain packs the guest mounted, each with its digest.
    pub toolchains: Vec<ToolchainRecord>,
    /// The host ports the guest could reach (ADR 0034).
    pub ports: Vec<u16>,
    /// What the start checks found.
    pub checks: ChecksRecord,
    /// The commands, in the order they ran, each with how it ended.
    pub commands: Vec<CommandRecord>,
}

impl Receipt {
    /// Builds the receipt of a run from the values the run used and the results it got.
    pub(crate) fn new(
        image_digest: String,
        grants: &[crate::Grant],
        rules: &crate::EgressRules,
        decisions: Vec<Decision>,
        changeset: Changeset,
        report: &GuestReport,
        commands: Vec<CommandRecord>,
    ) -> Receipt {
        Receipt {
            image_digest,
            grants: grants
                .iter()
                .map(|grant| GrantRecord {
                    host: grant.host.clone(),
                    guest: grant.guest.clone(),
                    access: grant.access,
                })
                .collect(),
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
        }
    }
}

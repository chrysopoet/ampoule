//! The receipt of a run (ADR 0005, ADR 0008): what a run was allowed to do, what it did, and what was
//! checked before its command ran. It holds no secret value and is not signed (ADR 0004).

use std::path::PathBuf;

use crate::{Access, Changeset, Decision, GuestExit, GuestReport, Host, SecretBinding};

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

/// The record of one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// The digest of the image the guest booted, as its build states it.
    pub image_digest: String,
    /// The grants: the workspace, and the request's extra folders.
    pub grants: Vec<GrantRecord>,
    /// The hosts the policy allowed.
    pub hosts: Vec<Host>,
    /// The secret bindings: names and the hosts they may go to. Never values.
    pub bindings: Vec<SecretBinding>,
    /// Every request the relay decided on, in order.
    pub decisions: Vec<Decision>,
    /// What the command changed in its workspace.
    pub changeset: Changeset,
    /// What the start checks found.
    pub checks: ChecksRecord,
    /// How the command ended.
    pub exit: GuestExit,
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
        exit: GuestExit,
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
            exit,
        }
    }
}

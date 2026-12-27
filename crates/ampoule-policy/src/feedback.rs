//! Host-side review of one exact exception or external operation.
use crate::PolicyFile;
use ampoule_sandbox::{Host, IgnoreFile, IgnoreRules, Kind};
use std::collections::HashSet;
use std::path::Path;

/// Immutable preview. Content identifiers refer to host-verified snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Action {
    /// Read one regular project file.
    Read(String),
    /// Contact one host over the fixed secure transport.
    Contact(Host),
    /// Push one commit to the named repository and branch.
    Push {
        /// Destination host.
        host: Host,
        /// Repository path.
        repository: String,
        /// Branch name.
        branch: String,
        /// Immutable commit identifier.
        commit: String,
    },
    /// Publish an artifact at an exact destination.
    Publish {
        /// Destination host.
        host: Host,
        /// Artifact path.
        artifact: String,
        /// Immutable content identifier.
        digest: String,
    },
}

/// Reason shown beside the preview.
#[derive(Debug, PartialEq, Eq)]
pub enum Reason {
    /// The skip list excludes this file or one of its parents.
    Skip,
    /// No policy host rule covers this destination.
    MissingHost,
    /// Even an allowed host requires separate approval of an external write.
    ExternalWrite,
}

/// Current host authority. Change the revision on any policy or input change.
#[derive(Clone, Copy)]
pub struct Live {
    /// Unique session identity.
    pub session: u64,
    /// Current authority revision.
    pub revision: u64,
    /// Monotonic host ticks.
    pub now: u64,
}

/// Why the host adapter was never called.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No relevant denial or unsupported target.
    Unsupported,
    /// This exact offer was already presented.
    Repeated,
    /// Authority changed, ended or could not be confirmed.
    Stale,
    /// The reviewer declined.
    Cancelled,
}

/// One owner keeps this object for the entire session.
pub struct Session<'a> {
    policy: &'a PolicyFile,
    start: Live,
    expires: u64,
    offered: HashSet<Action>,
}

fn relative(value: &str) -> bool {
    value.len() <= 1024
        && value.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.starts_with('-')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

fn digest_id(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && value.bytes().any(|b| b != b'0')
}

impl<'a> Session<'a> {
    /// Bind an immutable policy and an exclusive expiry tick.
    pub fn new(policy: &'a PolicyFile, start: Live, expires: u64) -> Self {
        Self {
            policy,
            start,
            expires,
            offered: HashSet::new(),
        }
    }

    fn reason(&self, action: &Action) -> Option<Reason> {
        let host = match action {
            Action::Read(path) if relative(path) => {
                let file = IgnoreFile {
                    dir: Default::default(),
                    text: self.policy.skip.join("\n"),
                };
                return IgnoreRules::new(&[file], &[])
                    .ignores(Path::new(path), Kind::File)
                    .then_some(Reason::Skip);
            }
            Action::Contact(host) => host,
            Action::Push {
                host,
                repository,
                branch,
                commit,
            } if relative(repository)
                && relative(branch)
                && matches!(commit.len(), 40 | 64)
                && digest_id(commit) =>
            {
                host
            }
            Action::Publish {
                host,
                artifact,
                digest,
            } if relative(artifact) && digest.len() == 64 && digest_id(digest) => host,
            _ => return None,
        };
        if !self
            .policy
            .network
            .hosts()
            .iter()
            .any(|rule| rule.matches(host))
        {
            Some(Reason::MissingHost)
        } else if matches!(action, Action::Contact(_)) {
            None
        } else {
            Some(Reason::ExternalWrite)
        }
    }

    /// Check authority on both sides of review. The callback receives exactly
    /// the reviewed action once. The result is the adapter's own outcome.
    pub fn review<T>(
        &mut self,
        action: Action,
        mut current: impl FnMut() -> Option<Live>,
        approve: impl FnOnce(&Action, Reason) -> bool,
        dispatch: impl FnOnce(&Action) -> T,
    ) -> Result<T, Refusal> {
        let mut check = |since| {
            current()
                .filter(|live| {
                    live.session == self.start.session
                        && live.revision == self.start.revision
                        && live.now >= since
                        && live.now < self.expires
                })
                .ok_or(Refusal::Stale)
        };
        let before = check(self.start.now)?;
        let reason = self.reason(&action).ok_or(Refusal::Unsupported)?;
        if self.offered.len() >= 256 {
            return Err(Refusal::Unsupported);
        }
        if !self.offered.insert(action.clone()) {
            return Err(Refusal::Repeated);
        }
        if !approve(&action, reason) {
            return Err(Refusal::Cancelled);
        }
        check(before.now)?;
        Ok(dispatch(&action))
    }
}

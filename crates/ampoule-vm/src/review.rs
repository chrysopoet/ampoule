//! Named sessions with disjoint action checkpoints. No unreviewed host writes.
use crate::{Prepared, Vm, VmError, VmSession};
use ampoule_sandbox::{
    Applied, Changeset, Conflicts, EgressRules, GuestCommand, GuestExit, GuestOutcome, Pending,
    Receipt, Run,
};

/// An unsuccessful review. Drop the private session on failure.
#[derive(Debug)]
pub enum Failure {
    /// Unsupported grants, overlap or an unsafe publication unit.
    Unsupported,
    /// The caller's input revision or private workspace changed.
    Stale,
    /// The sandbox failed.
    Vm(VmError),
}

impl From<VmError> for Failure {
    fn from(error: VmError) -> Self {
        Self::Vm(error)
    }
}

impl From<ampoule_sandbox::Error> for Failure {
    fn from(error: ampoule_sandbox::Error) -> Self {
        Self::Vm(error.into())
    }
}

/// A checkpoint in the final receipt. The host tracks complete read evidence
/// under the supplied revision, including missing paths and toolchain state.
pub struct Action {
    /// Zero-based index in the receipt's command list.
    pub index: usize,
    /// Host input revision at dispatch.
    pub revision: u64,
    /// New pending paths of this command, before ignore filtering.
    pub changes: Changeset,
}

/// One private session with no external grants or seeds.
pub struct Named {
    name: String,
    session: VmSession,
    actions: Vec<Action>,
    pending: Pending,
}

/// A stopped session. Dropping this value discards its uncommitted changes.
pub struct Review {
    name: String,
    run: Run,
    actions: Vec<Action>,
    pending: Pending,
}

impl Named {
    /// Use a unique name from the host's session registry.
    pub fn open(vm: &Vm, name: String, prepared: Prepared) -> Result<Self, Failure> {
        let request = prepared.request();
        if name.trim().is_empty()
            || !request.grants.is_empty()
            || !request.ports.is_empty()
            || !request.sockets.is_empty()
            || !request.seeds.is_empty()
            || request.rules != EgressRules::default()
        {
            return Err(Failure::Unsupported);
        }
        let session = vm.open(prepared)?;
        Ok(Self {
            name,
            session,
            actions: Vec::new(),
            pending: Pending::default(),
        })
    }

    /// Run once. Consuming the session prevents a failed checkpoint leaving
    /// a publishable result. Overwriting an earlier private edit is unsupported.
    pub fn exec(
        mut self,
        revision: u64,
        command: GuestCommand,
    ) -> Result<(Self, GuestOutcome), Failure> {
        let copy = self.session.changes()?;
        if copy.list()? != self.pending {
            return Err(Failure::Stale);
        }
        let out = self.session.session().exec(command)?;
        let after = copy.list()?;
        let before = &self.pending;
        if after.only(&before.changeset) != *before {
            return Err(Failure::Unsupported);
        }
        let mut changes = after.changeset.clone();
        let new = |c: &ampoule_sandbox::Change| !before.seen.contains_key(&c.path);
        changes.added.retain(new);
        changes.changed.retain(new);
        changes.deleted.retain(new);
        self.actions.push(Action {
            index: self.actions.len(),
            revision,
            changes,
        });
        self.pending = after;
        Ok((self, out))
    }

    /// Stop the guest and match each command with its receipt slot.
    pub fn finish(self) -> Result<Review, Failure> {
        let run = self.session.finish()?;
        if run.receipt.commands.len() != self.actions.len() || run.workspace.list()? != self.pending
        {
            return Err(Failure::Stale);
        }
        Ok(Review {
            name: self.name,
            run,
            actions: self.actions,
            pending: self.pending,
        })
    }
}

impl Review {
    /// Name assigned at open.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Original execution record, including commands later undone.
    pub fn receipt(&self) -> &Receipt {
        &self.run.receipt
    }

    /// Actions still present in the copy.
    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    /// Discard just the latest action. Never overwrite a host conflict.
    pub fn rewind(mut self) -> Result<Self, Failure> {
        let last = self.actions.pop().ok_or(Failure::Unsupported)?;
        if self.run.workspace.list()? != self.pending {
            return Err(Failure::Stale);
        }
        let result = self.run.workspace.discard(&last.changes, Conflicts::Skip)?;
        if !result.skipped.is_empty() || result.discarded != last.changes {
            return Err(Failure::Stale);
        }
        let now = self.run.workspace.list()?;
        if self.pending.only(&now.changeset) != now
            || last.changes.paths().any(|path| now.seen.contains_key(path))
            || now.changeset.paths().count() + last.changes.paths().count()
                != self.pending.changeset.paths().count()
        {
            return Err(Failure::Stale);
        }
        self.pending = now;
        Ok(self)
    }

    /// Publish one reviewed path only. The host must verify all remaining
    /// read revisions and authority under its own exclusion through apply.
    /// Always inspect the returned per-path refusals. Other edits are dropped.
    pub fn apply(
        self,
        index: usize,
        current: impl Fn(&Action) -> bool,
    ) -> Result<Applied, Failure> {
        let action = self.actions.get(index).ok_or(Failure::Unsupported)?;
        let wanted = &action.changes;
        if self.run.receipt.commands[index].exit != GuestExit::Code(0)
            || wanted.paths().count() != 1
            || self.run.receipt.changeset.only(wanted) != *wanted
        {
            return Err(Failure::Unsupported);
        }
        if !self.actions.iter().all(current) || self.run.workspace.list()? != self.pending {
            return Err(Failure::Stale);
        }
        Ok(self.run.workspace.apply(&self.pending.only(wanted))?)
    }

    /// Explicit discard of the entire private copy.
    pub fn discard(self) -> Result<(), Failure> {
        self.run.workspace.delete()?;
        Ok(())
    }
}

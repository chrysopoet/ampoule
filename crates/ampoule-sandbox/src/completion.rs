//! Observe a single disposable command without retaining the ability to run it.
use crate::{EgressRules, ErrorCode, GuestCommand, GuestExit, Request, Sandbox, Usage};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

/// What the adapter knows about the dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// An external capability was requested.
    Refused,
    /// Cancellation was observed before dispatch.
    Cancelled,
    /// Opening a world failed before dispatch.
    OpenFailed(ErrorCode),
    /// Dispatch was attempted but no exit was obtained.
    Lost(ErrorCode),
    /// The actual exit, including interruption and timeout.
    Exited(GuestExit),
}

/// Cleanup evidence for the private world and its copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cleanup {
    /// The adapter never opened a world.
    Unneeded,
    /// The guest stopped and the private workspace was deleted.
    Removed,
    /// Cleanup could not be confirmed.
    Unknown(ErrorCode),
}

/// A terminal observation. This is not a grant or an apply handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Report {
    /// Caller-assigned operation number.
    pub id: u64,
    /// Caller-assigned revision of the input.
    pub revision: u64,
    /// The result of the one command attempt.
    pub outcome: Outcome,
    /// Cancellation as observed after teardown.
    pub cancelled: bool,
    /// What could be verified about removal.
    pub cleanup: Cleanup,
    /// World usage if finish succeeded, including interrupted attempts.
    pub usage: Option<Usage>,
}

/// Read-only in-process view shared with a resumed caller.
#[derive(Clone)]
pub struct Observer(Arc<OnceLock<Report>>);

impl Observer {
    /// None means no final report has been published. Never retry based on absence.
    pub fn report(&self) -> Option<Report> {
        self.0.get().copied()
    }
}

/// One attempt. Running consumes it, leaving only its observers.
pub struct Operation {
    id: u64,
    revision: u64,
    observer: Observer,
}

impl Operation {
    /// Create a single attempt and an independently retainable observer.
    pub fn new(id: u64, revision: u64) -> (Self, Observer) {
        let observer = Observer(Arc::default());
        let operation = Self {
            id,
            revision,
            observer: observer.clone(),
        };
        (operation, observer)
    }

    /// Run in a private world, notifying the caller at the start of teardown.
    /// The caller must not clear the interruption flag or panic in the callback.
    pub fn run(
        self,
        sandbox: &Sandbox<'_>,
        request: Request,
        command: GuestCommand,
        closing: impl FnOnce(),
    ) -> Report {
        let flag = command.interrupted.clone();
        let cancelled = || flag.as_ref().is_some_and(|f| f.load(Ordering::SeqCst));
        let finish = |outcome, cleanup, usage| {
            let report = Report {
                id: self.id,
                revision: self.revision,
                outcome,
                cancelled: cancelled(),
                cleanup,
                usage,
            };
            *self.observer.0.get_or_init(|| report)
        };
        if cancelled() {
            return finish(Outcome::Cancelled, Cleanup::Unneeded, None);
        }
        if !request.grants.is_empty()
            || !request.ports.is_empty()
            || !request.sockets.is_empty()
            || request.rules != EgressRules::default()
        {
            return finish(Outcome::Refused, Cleanup::Unneeded, None);
        }
        let mut session = match sandbox.open(request) {
            Ok(session) => session,
            Err(e) => {
                return finish(
                    Outcome::OpenFailed(e.code()),
                    Cleanup::Unknown(e.code()),
                    None,
                )
            }
        };
        let outcome = if cancelled() {
            Outcome::Cancelled
        } else {
            match session.exec(command) {
                Ok(result) => Outcome::Exited(result.exit),
                Err(e) => {
                    drop(session);
                    return finish(Outcome::Lost(e.code()), Cleanup::Unknown(e.code()), None);
                }
            }
        };
        closing();
        let run = match session.finish() {
            Ok(run) => run,
            Err(e) => return finish(outcome, Cleanup::Unknown(e.code()), None),
        };
        let cleanup = match run.workspace.delete() {
            Ok(()) => Cleanup::Removed,
            Err(e) => Cleanup::Unknown(e.code()),
        };
        finish(outcome, cleanup, Some(run.usage))
    }
}

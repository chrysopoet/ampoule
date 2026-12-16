//! A session tree: forks of one sandbox session, one level deep. Each fork is a clone of a command
//! the session kept, started on a call the caller predicts, and held until the caller adopts it
//! with the real call or discards it. The session decides when a fork's result may be given; the
//! prediction, and whether to fork at all, are the caller's.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::{CloneCommand, CloneEnd, CloneRun, CloneSource, Error, Guest, GuestOutcome, Usage};

/// A fork of a sandbox session, by its number in that session ([`crate::Session::fork`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ForkId(u64);

impl ForkId {
    /// The fork's number in its session, as [`Error::ForkUnknown`] names it.
    pub fn number(self) -> u64 {
        self.0
    }
}

/// What a fork is started with: the call it predicts, which the kept command reads on its standard
/// input, and how long it may run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForkRequest {
    /// The predicted call. The fork's result is given only for a real call of exactly these bytes.
    pub call: Vec<u8>,
    /// How long the fork may run, from its start. At the limit it is stopped, and its outcome, if
    /// adopted, is [`crate::GuestExit::TimedOut`].
    pub timeout: Option<Duration>,
}

impl ForkRequest {
    /// A fork that predicts `call`, with no limit.
    pub fn new(call: impl Into<Vec<u8>>) -> ForkRequest {
        ForkRequest {
            call: call.into(),
            timeout: None,
        }
    }
}

/// What adopting a fork gave ([`crate::Session::adopt`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Adoption {
    /// The real call is the fork's, byte for byte, and no command ran in the session since its
    /// source was kept: the fork's outcome, memory and receipt, as a swarm's clone gives them.
    Matched(Box<CloneEnd>),
    /// The fork's result cannot stand for the real call. The fork was stopped, and nothing of it
    /// was given; the caller runs the real call itself.
    Missed(Miss),
}

/// Why a fork's result cannot stand for the real call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// The real call is not the predicted one.
    Call,
    /// A command ran in the session since the fork's source was kept, so the fork answered from a
    /// world the real call no longer sees.
    Stale,
}

impl Miss {
    /// The miss's stable name, as a caller or a log reads it.
    pub fn as_str(self) -> &'static str {
        match self {
            Miss::Call => "call",
            Miss::Stale => "stale",
        }
    }
}

/// A fork that runs, or has ended and waits to be adopted.
pub(crate) struct Fork {
    /// The predicted call.
    call: Vec<u8>,
    /// The session's command count when its source was kept.
    turn: usize,
    /// The kept state's digest.
    digest: String,
    /// The kept command, as the receipt records it.
    command: Vec<String>,
    /// Stops the clone when set.
    interrupted: Arc<AtomicBool>,
    run: Box<dyn CloneRun>,
}

/// A fork, held back until the real call is known.
pub(crate) struct Held {
    /// The kept state's digest.
    pub digest: String,
    /// The kept command, as the receipt records it.
    pub command: Vec<String>,
    run: Box<dyn CloneRun>,
}

impl Held {
    /// Waits for the fork to end.
    pub fn wait(self) -> Result<(GuestOutcome, Usage), Error> {
        self.run.wait()
    }
}

/// The forks of one sandbox session, and the sources it kept, each at the command count it was
/// kept at.
#[derive(Default)]
pub(crate) struct Forks {
    next: u64,
    held: Vec<(ForkId, Fork)>,
    /// Forks that missed: told to stop, not yet waited for.
    stopping: Vec<Fork>,
    kept: Vec<(String, usize)>,
}

impl Forks {
    /// Notes that the session kept `digest` when it had run `turn` commands.
    pub fn kept(&mut self, digest: &str, turn: usize) {
        self.kept.retain(|(seen, _)| seen != digest);
        self.kept.push((digest.to_string(), turn));
    }

    /// Starts a fork of `source` on `guest`, when the session kept it at `turn`, its current
    /// command count.
    pub fn start(
        &mut self,
        guest: &mut dyn Guest,
        source: &CloneSource,
        request: ForkRequest,
        turn: usize,
    ) -> Result<ForkId, Error> {
        let current = self
            .kept
            .iter()
            .any(|(digest, at)| *digest == source.digest && *at == turn);
        if !current {
            return Err(Error::ForkStale {
                digest: source.digest.clone(),
            });
        }
        let interrupted = Arc::new(AtomicBool::new(false));
        let run = guest.start_clone(
            source,
            &CloneCommand {
                input: request.call.clone(),
                timeout: request.timeout,
                interrupted: Some(interrupted.clone()),
            },
        )?;
        self.next += 1;
        let id = ForkId(self.next);
        self.held.push((
            id,
            Fork {
                call: request.call,
                turn,
                digest: source.digest.clone(),
                command: source.command.clone(),
                interrupted,
                run,
            },
        ));
        Ok(id)
    }

    /// The forks held, in the order they were started.
    pub fn ids(&self) -> Vec<ForkId> {
        self.held.iter().map(|(id, _)| *id).collect()
    }

    /// Takes the fork `id` out to adopt it with the real `call` at the session's command count
    /// `turn`: held back for the caller when it matches, stopped when it misses.
    pub fn adopt(
        &mut self,
        id: ForkId,
        call: &[u8],
        turn: usize,
    ) -> Result<Result<Held, Miss>, Error> {
        let fork = self.take(&[id])?.remove(0);
        let miss = if fork.turn != turn {
            Some(Miss::Stale)
        } else if fork.call != call {
            Some(Miss::Call)
        } else {
            None
        };
        if let Some(miss) = miss {
            // Told to stop, and waited for later, so a miss does not delay the caller's own run.
            fork.interrupted.store(true, Ordering::SeqCst);
            self.stopping.push(fork);
            return Ok(Err(miss));
        }
        Ok(Ok(Held {
            digest: fork.digest,
            command: fork.command,
            run: fork.run,
        }))
    }

    /// Stops the forks `ids`, all at once, with the forks that missed: every one is told to stop
    /// before any is waited for. An id the session does not hold, or one named twice, refuses them
    /// all, and none is stopped.
    pub fn discard(&mut self, ids: &[ForkId]) -> Result<(), Error> {
        let mut forks = self.take(ids)?;
        forks.append(&mut self.stopping);
        stop(forks);
        Ok(())
    }

    /// Stops every fork held, and waits for the forks that missed.
    pub fn discard_all(&mut self) {
        let mut forks: Vec<Fork> = std::mem::take(&mut self.held)
            .into_iter()
            .map(|(_, fork)| fork)
            .collect();
        forks.append(&mut self.stopping);
        stop(forks);
    }

    /// Takes the forks `ids` out, or none of them when one is not held or is named twice.
    fn take(&mut self, ids: &[ForkId]) -> Result<Vec<Fork>, Error> {
        for (n, id) in ids.iter().enumerate() {
            let held = self.held.iter().any(|(seen, _)| seen == id);
            if !held || ids[..n].contains(id) {
                return Err(Error::ForkUnknown { fork: id.0 });
            }
        }
        let mut taken = vec![];
        for id in ids {
            let at = self
                .held
                .iter()
                .position(|(seen, _)| seen == id)
                .expect("checked above");
            taken.push(self.held.remove(at).1);
        }
        Ok(taken)
    }
}

/// Tells every fork to stop, then waits for each, so they stop together. What a stopped fork gave
/// is dropped: it was not asked for.
fn stop(forks: Vec<Fork>) {
    for fork in &forks {
        fork.interrupted.store(true, Ordering::SeqCst);
    }
    for fork in forks {
        let _ = fork.run.wait();
    }
}

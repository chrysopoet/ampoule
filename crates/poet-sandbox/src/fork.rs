//! A session tree: forks of one sandbox session, one level deep. Each fork is a clone of a command
//! the session kept, started on a call the caller predicts, and held until the caller adopts it
//! with the real call or discards it. The session decides when a fork's result may be given; the
//! prediction, and whether to fork at all, are the caller's.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{
    CloneCommand, CloneEnd, ClonePriority, CloneRun, CloneSource, Error, ForkResource, Guest,
    GuestOutcome, Usage,
};

/// How a swarm paces its clones across waves ([`crate::Session::swarm_paced`]): the most clones
/// running at once, and the quiet interval after a clone finishes before another is admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwarmWave {
    max_in_flight: usize,
    cooldown: Duration,
}

impl SwarmWave {
    /// Builds a wave pacing policy. Returns `None` when `max_in_flight == 0`.
    pub const fn new(max_in_flight: usize, cooldown: Duration) -> Option<SwarmWave> {
        if max_in_flight == 0 {
            return None;
        }
        Some(SwarmWave {
            max_in_flight,
            cooldown,
        })
    }

    /// Balanced default for swarms sharing unified memory with active model decode: at most two
    /// clones in flight at once with a 4 ms cooldown between completions and the next admission.
    pub const fn model_friendly() -> SwarmWave {
        SwarmWave {
            max_in_flight: 2,
            cooldown: Duration::from_millis(4),
        }
    }

    /// Single-file pacing (`max_in_flight = 1`, 4 ms cooldown) for tight decode retention or
    /// constrained memory envelopes.
    pub const fn conservative() -> SwarmWave {
        SwarmWave {
            max_in_flight: 1,
            cooldown: Duration::from_millis(4),
        }
    }

    /// Cold-image read-ahead pacing (`max_in_flight = 4`, zero cooldown): saturates parallel
    /// `F_RDADVISE` cold-pack throughput while avoiding the NVMe queue saturation that degrades
    /// co-executing GPU decode tail latency at higher concurrency.
    pub const fn cold_readahead_friendly() -> SwarmWave {
        SwarmWave {
            max_in_flight: 4,
            cooldown: Duration::ZERO,
        }
    }

    /// Maximum clones allowed to run concurrently. Always at least one.
    pub const fn max_in_flight(self) -> usize {
        self.max_in_flight
    }

    /// Minimum quiet interval after a completion before admitting the next clone.
    pub const fn cooldown(self) -> Duration {
        self.cooldown
    }
}

/// Whether a swarm admission controller permits starting another clone now
/// ([`SwarmAdmission::try_admit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// Start the next clone now.
    Admit,
    /// The concurrent wave is full; wait for an in-flight clone to finish first.
    Full,
    /// A slot is free, but the inter-wave cooldown has this much time remaining.
    Cooldown(Duration),
}

/// Caller-owned admission control for [`crate::Session::swarm_with_admission`].
///
/// Decouples `poet-sandbox` from any external budget or scheduler crate: callers can use
/// [`WavePacer`] directly or adapt an external gate (such as `poet_budget::WaveGate`) in a few
/// lines without adding a dependency to `poet-sandbox`.
pub trait SwarmAdmission {
    /// Maximum clones this controller will ever allow in flight at once, when bounded.
    ///
    /// [`crate::Session::swarm_with_admission`] uses this bound to check [`ForkBudget`] against
    /// peak concurrency rather than total swarm size. Returns `None` when unbounded.
    fn max_in_flight(&self) -> Option<usize> {
        None
    }

    /// Attempt to admit one clone at `now`.
    fn try_admit(&mut self, now: Instant) -> Admission;

    /// Record completion of one clone at `now`.
    fn finish(&mut self, now: Instant);
}

/// Pure, caller-clocked wave pacer implementing [`SwarmAdmission`] for a [`SwarmWave`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavePacer {
    wave: SwarmWave,
    in_flight: usize,
    last_finish: Option<Instant>,
}

impl WavePacer {
    /// Creates an idle pacer enforcing `wave`.
    pub const fn new(wave: SwarmWave) -> WavePacer {
        WavePacer {
            wave,
            in_flight: 0,
            last_finish: None,
        }
    }

    /// The wave policy enforced by this pacer.
    pub const fn wave(&self) -> SwarmWave {
        self.wave
    }

    /// The number of clones currently recorded as in flight.
    pub const fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Checks whether a clone may start at `now` without mutating state.
    pub fn check(&self, now: Instant) -> Admission {
        if self.in_flight >= self.wave.max_in_flight {
            return Admission::Full;
        }
        if let Some(last) = self.last_finish {
            let elapsed = now.saturating_duration_since(last);
            if let Some(remaining) = self.wave.cooldown.checked_sub(elapsed) {
                if !remaining.is_zero() {
                    return Admission::Cooldown(remaining);
                }
            }
        }
        Admission::Admit
    }

    /// Attempts to admit one clone at `now`, incrementing [`WavePacer::in_flight`] only on
    /// [`Admission::Admit`].
    pub fn try_admit(&mut self, now: Instant) -> Admission {
        let decision = self.check(now);
        if decision == Admission::Admit {
            self.in_flight += 1;
        }
        decision
    }

    /// Records completion of one in-flight clone at `now`, starting the cooldown window.
    /// Returns `false` if no clone was recorded as in flight.
    pub fn finish(&mut self, now: Instant) -> bool {
        if self.in_flight == 0 {
            return false;
        }
        self.in_flight -= 1;
        self.last_finish = Some(now);
        true
    }
}

impl SwarmAdmission for WavePacer {
    fn max_in_flight(&self) -> Option<usize> {
        Some(self.wave.max_in_flight)
    }

    fn try_admit(&mut self, now: Instant) -> Admission {
        WavePacer::try_admit(self, now)
    }

    fn finish(&mut self, now: Instant) {
        let _ = WavePacer::finish(self, now);
    }
}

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
/// input, how long it may run, and how it stands against other work on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkRequest {
    /// The predicted call. The fork's result is given only for a real call of exactly these bytes.
    pub call: Vec<u8>,
    /// How long the fork may run, from its start. At the limit it is stopped, and its outcome, if
    /// adopted, is [`crate::GuestExit::TimedOut`].
    pub timeout: Option<Duration>,
    /// How the fork stands against other work for a processor: by default
    /// [`ClonePriority::Background`], since no one waits for a guess yet.
    pub priority: ClonePriority,
}

impl ForkRequest {
    /// A fork that predicts `call`, with no limit, at [`ClonePriority::Background`].
    pub fn new(call: impl Into<Vec<u8>>) -> ForkRequest {
        ForkRequest {
            call: call.into(),
            timeout: None,
            priority: ClonePriority::Background,
        }
    }
}

impl Default for ForkRequest {
    /// A fork with an empty call, as [`ForkRequest::new`] makes one.
    fn default() -> ForkRequest {
        ForkRequest::new(Vec::new())
    }
}

/// The most a sandbox session's forks may hold at once ([`crate::Session::set_fork_budget`]):
/// a fork past any limit is refused with [`Error::ForkBudgetExceeded`]. Each limit is `None` for
/// none, and the default has none. Every fork the session has not waited for counts, a missed one
/// too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForkBudget {
    /// The most forks.
    pub forks: Option<u64>,
    /// The most bytes of memory. A fork is charged the largest peak footprint of a fork of the
    /// session that ended, or, before one has, the memory its source keeps.
    pub memory: Option<u64>,
    /// The most processors. A fork is charged the world's processors.
    pub processors: Option<u64>,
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
    /// The memory its source keeps: its charge until a fork of the session has ended.
    kept_memory: u64,
    /// The processors it runs on.
    processors: u64,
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
    pub fn wait(self) -> Result<(GuestOutcome, Usage, crate::Changeset), Error> {
        self.run.wait_with_changes()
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
    kept: Vec<(CloneSource, usize)>,
    budget: ForkBudget,
    /// The largest peak footprint of a fork that ended.
    measured: Option<u64>,
}

impl Forks {
    /// Sets the budget the forks started from now on are checked against.
    pub fn set_budget(&mut self, budget: ForkBudget) {
        self.budget = budget;
    }

    /// Notes what a fork held when it ended, so later forks are charged it.
    pub fn ended(&mut self, usage: &Usage) {
        if let Some(peak) = usage.peak_footprint.or(usage.peak_memory) {
            self.measured = Some(self.measured.map_or(peak, |seen| seen.max(peak)));
        }
    }

    /// Refuses a fork of a source that keeps `kept_memory`, on `processors`, when the forks not
    /// yet waited for would hold more with it than the budget allows.
    pub fn check_budget(&self, kept_memory: u64, processors: u64, count: u64) -> Result<(), Error> {
        let outstanding = || {
            self.held
                .iter()
                .map(|(_, fork)| fork)
                .chain(self.stopping.iter())
        };
        let memory = |kept: u64| u128::from(self.measured.unwrap_or(kept));
        let count = u128::from(count);
        let wanted = [
            (
                ForkResource::Forks,
                self.budget.forks,
                outstanding().count() as u128 + count,
            ),
            (
                ForkResource::Memory,
                self.budget.memory,
                outstanding()
                    .map(|fork| memory(fork.kept_memory))
                    .sum::<u128>()
                    .saturating_add(memory(kept_memory) * count),
            ),
            (
                ForkResource::Processors,
                self.budget.processors,
                outstanding()
                    .map(|fork| u128::from(fork.processors))
                    .sum::<u128>()
                    .saturating_add(u128::from(processors) * count),
            ),
        ];
        for (resource, limit, wanted) in wanted {
            if let Some(limit) = limit.filter(|limit| wanted > u128::from(*limit)) {
                return Err(Error::ForkBudgetExceeded {
                    resource,
                    limit,
                    wanted: u64::try_from(wanted).unwrap_or(u64::MAX),
                });
            }
        }
        Ok(())
    }

    /// Retain the exact source, including its charge and receipt fields.
    pub fn kept(&mut self, source: &CloneSource, turn: usize) {
        self.kept.retain(|(seen, at)| seen != source && *at == turn);
        self.kept.push((source.clone(), turn));
    }

    /// Clears all kept warm-world sources, for example after rewinding the workspace layer.
    pub fn invalidate_sources(&mut self) {
        self.kept.clear();
    }

    pub fn check_source(&self, source: &CloneSource, turn: usize) -> Result<(), Error> {
        if self
            .kept
            .iter()
            .any(|(seen, at)| seen == source && *at == turn)
        {
            return Ok(());
        }
        Err(Error::ForkStale {
            digest: if source.digest.len() == 64
                && source.digest.bytes().all(|b| b.is_ascii_hexdigit())
            {
                source.digest.clone()
            } else {
                "redacted".into()
            },
        })
    }

    /// Starts a fork of `source` on `guest`, with `processors`, when the session kept it at
    /// `turn`, its current command count, and the budget allows it.
    pub fn start(
        &mut self,
        guest: &mut dyn Guest,
        source: &CloneSource,
        request: ForkRequest,
        turn: usize,
        processors: u64,
    ) -> Result<ForkId, Error> {
        self.check_source(source, turn)?;
        self.check_budget(source.memory, processors, 1)?;
        let interrupted = Arc::new(AtomicBool::new(false));
        let run = guest.start_clone(
            source,
            &CloneCommand {
                input: request.call.clone(),
                timeout: request.timeout,
                interrupted: Some(interrupted.clone()),
                priority: request.priority,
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
                kept_memory: source.memory,
                processors,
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
        self.stop(forks);
        Ok(())
    }

    /// Stops every fork held, and waits for the forks that missed.
    pub fn discard_all(&mut self) {
        let mut forks: Vec<Fork> = std::mem::take(&mut self.held)
            .into_iter()
            .map(|(_, fork)| fork)
            .collect();
        forks.append(&mut self.stopping);
        self.stop(forks);
    }

    /// Stops `forks` together, and notes what each held.
    fn stop(&mut self, forks: Vec<Fork>) {
        for usage in stop(forks) {
            self.ended(&usage);
        }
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
/// is dropped: it was not asked for. What each held is returned, for the memory charge of later
/// forks.
fn stop(forks: Vec<Fork>) -> Vec<Usage> {
    for fork in &forks {
        fork.interrupted.store(true, Ordering::SeqCst);
    }
    forks
        .into_iter()
        .filter_map(|fork| fork.run.wait().ok())
        .map(|(_, usage)| usage)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swarm_wave_rejects_zero_and_provides_calibrated_presets() {
        assert_eq!(SwarmWave::new(0, Duration::from_millis(4)), None);
        let wave = SwarmWave::new(3, Duration::from_millis(7)).expect("valid wave");
        assert_eq!(wave.max_in_flight(), 3);
        assert_eq!(wave.cooldown(), Duration::from_millis(7));
        assert_eq!(SwarmWave::model_friendly().max_in_flight(), 2);
        assert_eq!(
            SwarmWave::model_friendly().cooldown(),
            Duration::from_millis(4)
        );
        assert_eq!(SwarmWave::conservative().max_in_flight(), 1);
        assert_eq!(
            SwarmWave::conservative().cooldown(),
            Duration::from_millis(4)
        );
        assert_eq!(SwarmWave::cold_readahead_friendly().max_in_flight(), 4);
        assert_eq!(
            SwarmWave::cold_readahead_friendly().cooldown(),
            Duration::ZERO
        );
    }

    #[test]
    fn wave_pacer_enforces_concurrency_cap_and_cooldown() {
        let t0 = Instant::now();
        let mut pacer = WavePacer::new(SwarmWave::model_friendly());
        assert_eq!(pacer.max_in_flight(), Some(2));
        assert_eq!(pacer.try_admit(t0), Admission::Admit);
        assert_eq!(pacer.try_admit(t0), Admission::Admit);
        assert_eq!(pacer.in_flight(), 2);
        assert_eq!(pacer.try_admit(t0), Admission::Full);

        let t1 = t0 + Duration::from_millis(1);
        assert!(pacer.finish(t1));
        assert_eq!(pacer.in_flight(), 1);
        assert_eq!(
            pacer.try_admit(t1 + Duration::from_millis(1)),
            Admission::Cooldown(Duration::from_millis(3))
        );
        assert_eq!(pacer.in_flight(), 1);
        assert_eq!(
            pacer.try_admit(t1 + Duration::from_millis(4)),
            Admission::Admit
        );
        assert_eq!(pacer.in_flight(), 2);
        assert!(pacer.finish(t1 + Duration::from_millis(5)));
        assert!(pacer.finish(t1 + Duration::from_millis(6)));
        assert!(!pacer.finish(t1 + Duration::from_millis(7)));
    }
}

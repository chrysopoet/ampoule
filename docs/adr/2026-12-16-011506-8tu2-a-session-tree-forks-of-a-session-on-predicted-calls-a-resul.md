# ADR chrysopoet/ampoule/8tu2: A session tree: forks of a session on predicted calls, a result given only for the exact call

## Context

A caller that drives a session, such as an agent, often knows the next tool call before it can make it: the model is still writing, or the call waits on another result. A read-only call started early on a guess would have its answer ready when the real call comes, if the guess was right. A guess that is wrong must cost nothing but the work done, and must never stand in for the real call's answer.

A session can already keep a command that waits for its input and start clones of it at once, each its own world with the session's grants, writes that fail and no network on the belljar tier ([ADR nm3g](2026-12-14-230132-nm3g-a-swarm-clones-of-a-kept-command-on-the-belljar-tier-each-it.md)). A swarm gives every clone's result; a fork on a guess needs a result held back until the caller knows the real call.

## Decision

### The session tree

- **`Session::fork(source, ForkRequest)`** starts a clone of a source this session kept, on the call the caller predicts (`ForkRequest::call`, the bytes the kept command reads on its standard input), with a time limit if given, and returns a `ForkId` at once. The session holds the fork.
- **`Session::adopt(id, call)`** gives `Adoption::Matched` with the fork's `CloneEnd` (outcome, memory, its own receipt with `clone_of`) only when `call` is the predicted call byte for byte and no command ran in the session since the source was kept. Otherwise it gives `Adoption::Missed` with `Miss::Call` or `Miss::Stale`, and nothing of the fork. Either way the session no longer holds the fork.
- **`Session::discard(ids)`** tells every named fork to stop before it waits for any, so they stop together. An id the session does not hold, or one named twice, is `fork_unknown` and nothing is stopped. **`Session::forks()`** lists the forks held.
- **A fork from a source kept before the session's last command is refused** with `fork_stale`, since it would answer from a world the next call no longer sees.
- **A miss requests a stop without waiting for teardown.** The session waits at discard or finish. Dropping the session stops its forks. Running the real command can still take longer.
- **One level:** a fork keeps nothing and cannot be forked.
- **Read-only, with no network:** a fork is a clone, so its writes fail and, on the belljar tier, its connections are refused. It changes nothing the session sees.
- **A fork runs at background priority** (`ForkRequest::priority`, `ClonePriority::Background` by default), so a guess yields the processors to the session and to whatever else the machine runs that someone waits for. A caller that waits on a fork may ask for `Utility` or `Normal`. On the belljar tier the clone's runner takes it as `--priority` and gives it to belljar's priority for the clone's world (claims c9, c10).
- **The guess is the caller's.** ampoule decides only when a fork's result may be given. What to predict, and whether to fork at all, is for the program that uses it.

### What it costs

Measured with ledgerbook (`measurements/sandbox-sessions/fork.rs`, `measurements/sandbox-sessions/fork.toml`, measurement `ampoule-session-tree`): a read-only tool that checksums the files of `/usr` whose path holds the call's word, after a lead of 1.5 s in which the caller does not know the call. Against running the real call after the lead (`direct`), the session keeps the tool at the start of the lead and forks it on 1, 4 or 8 predicted calls, one right (`forked`), or none right (`missed`).

- **Each group's time to result, the processor time of the forks not used, and every run's pass are recorded** (claim c7).
- **A right guess gives the result at least 50 % sooner** with 4 forks than the call run after the lead (claim c8).

In Ledgerbook batch 20261227T103231-82bd (`priority.toml`, claim c11), all eight groups met a 250 ms median bound, one sixth of the 1.5 second lead. With no added workers, normal and background misses took 127.975 and 127.790 ms versus direct controls at 107.082 and 106.526 ms. With twelve host CPU workers the misses took 140.786 and 138.368 ms versus 117.036 and 115.134 ms. The median penalty was under 24 ms in all four comparisons. Background versus normal misses was within noise (two-sided rank p = 0.529 and 0.971). Each cell repeated the same call ten times on one Apple Silicon host with userland 2026.12.22. Priority on direct cells is a label only. These bounds describe the sample, with no speed guarantee for other calls.

## Consequences

**Positive**

- A right guess turns a tool call's time into the time to hand over a held result.
- A wrong guess never supplies an answer. The caller can start the real call before the session finishes discarding the guess.
- A held result can only stand for the exact call from the exact world, which the session checks, not the caller.

**Negative**

- Keeping the tool costs about as much as a command, on every turn the caller forks; it pays only when the lead is longer than that.
- Forks share the machine with the session. Four misses delayed the real call under both tested loads. The comparison found no clear reduction from background priority.
- The runner's command line gained `--priority`, so its protocol number rose: a runner built before it is refused with `runner_mismatch` until rebuilt.
- A fork cannot write and cannot reach the network, so only read-only calls are forked, until belljar's `clone-layer`.
- The measurement ran with belljar's working tree as it was, which its conditions record.
- Linux and Windows are not verified: the belljar tier is macOS only.

## Alternatives considered

- **Give a fork's result for a call that is close enough** (the same tool, other arguments). The caller would get an answer to a question it did not ask. Rejected for the exact bytes.
- **Let the caller check the match.** Every caller would carry the rule, and one that got it wrong would give a stale or wrong answer. Rejected for the check in the session.
- **Wait for a missed fork before answering.** The caller would pay the fork's remaining time for a guess that failed. Rejected for a fork told to stop and waited for later.
- **Forks of forks.** A tree of guesses multiplies the forks and the keep's cost for each level, with no use case yet. Not taken: one level.
- **Forks at the session's own priority.** A wrong guess would take processors from the real call as much as the call itself does. Rejected for background by default, which the caller can raise.
- **A swarm with the results kept back by the caller.** A swarm waits for every clone, so the caller cannot have one result while the others run, nor stop the rest. Rejected for a fork held one by one.

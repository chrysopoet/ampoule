+++
id = "chrysopoet/ampoule/8tu2"
area = "design"
needs = ["chrysopoet/ampoule/nm3g"]

[[claim]]
id = "c1"
text = "A fork's result is given only for its exact predicted call; a missed fork gives nothing and is stopped without delaying the caller, and the session waits for it by its end"
check = "test crates/ampoule-consumer/tests/consumer.rs::a_fork_is_adopted_only_for_the_exact_call_it_predicted"

[[claim]]
id = "c2"
text = "A fork from a source kept before the session's last command is refused, and one that ran across a command is missed as stale"
check = "test crates/ampoule-consumer/tests/consumer.rs::a_fork_from_before_the_sessions_last_command_is_stale"

[[claim]]
id = "c3"
text = "Discarded forks are stopped together, an unknown id stops none, and a session stops its forks when it ends"
check = "test crates/ampoule-consumer/tests/consumer.rs::discarded_forks_are_stopped_and_a_session_stops_its_forks_when_it_ends"

[[claim]]
id = "c4"
text = "On the belljar tier, a fork answers its predicted call with its connections refused and no write, and a missed fork gives nothing"
check = "test crates/ampoule-belljar/tests/machine.rs::a_fork_answers_its_predicted_call_with_no_network_and_a_missed_fork_gives_nothing"

[[claim]]
id = "c5"
text = "On the belljar tier, a clone is stopped when its interrupted flag is set, and its guest goes on"
check = "test crates/ampoule-belljar/tests/machine.rs::a_clone_is_stopped_when_its_interrupted_flag_is_set"

[[claim]]
id = "c6"
text = "The schema lists fork_unknown and fork_stale"
check = "test crates/ampoule-cli/tests/cli.rs::the_schema_lists_every_error_code_and_matches_its_snapshot"

[[claim]]
id = "c7"
text = "The time to result and the processor time of discarded forks are recorded for 1, 4 and 8 forks, right and wrong, and for the call run directly; every run passed"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-session-tree --group direct-4 --require-passed && ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-session-tree --group forked-1 --require-passed && ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-session-tree --group forked-4 --require-passed && ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-session-tree --group forked-8 --require-passed && ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-session-tree --group missed-4 --require-passed"

[[claim]]
id = "c8"
text = "With 4 forks and one right guess, the result comes at least 50 % sooner than the call run after the lead"
check = "measurement ampoule-session-tree time_to_result_ms forked-4 direct-4"
bound = "{'min_gain_percent': 50}"

[[claim]]
id = "c9"
text = "A fork's clone is started at background priority unless its request names another"
check = "test crates/ampoule-consumer/tests/consumer.rs::a_fork_runs_at_background_priority_unless_its_request_names_another"

[[claim]]
id = "c10"
text = "On the belljar tier, a clone's runner gives the priority of its command line to the clone's world"
check = "test crates/ampoule-belljar/tests/runner.rs::a_kept_command_is_kept_in_the_scratch_folder_and_a_clone_runner_runs_it_with_its_input"

[[claim]]
id = "c11"
text = "The four-miss and direct groups under both host loads each completed with median time to result at most 250 ms in the priority comparison"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/chrysopoet/ledgerbook/ledgerbook.db\" summary --measurement ampoule-fork-priority --batch 20261227T103231-82bd --require-completed --require-median-at-most time_to_result_ms=250ms"
+++
# A session tree: forks of a session on predicted calls, a result given only for the exact call

## Context

A caller that drives a session, such as an agent, often knows the next tool call before it can make it: the model is still writing, or the call waits on another result. A read-only call started early on a guess would have its answer ready when the real call comes, if the guess was right. A guess that is wrong must cost nothing but the work done, and must never stand in for the real call's answer.

A session can already keep a command that waits for its input and start clones of it at once, each its own world with the session's grants, writes that fail and no network on the belljar tier ([ADR nm3g](2026-12-14-230132-nm3g-a-swarm-clones-of-a-kept-command-on-the-belljar-tier-each-it.md)). A swarm gives every clone's result; a fork on a guess needs a result held back until the caller knows the real call.

## Current State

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

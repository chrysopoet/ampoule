+++
id = "chrysopoet/sandbox/swarms-forks-and-checkpoints"
area = "design"
needs = ["chrysopoet/sandbox/belljar-runner-and-packs"]

[[claim]]
id = "c1"
text = "A paused command is kept on the poet-vm tier and fanned out into parallel read-only or writable clones, each with its own input, private changeset, and signed receipt."
check = "test crates/poet-sandbox-consumer/tests/consumer.rs::writable_swarm_and_adopted_changes_stay_in_each_clones_receipt"

[[claim]]
id = "c2"
text = "After refusing a busy sibling, the guest keeps parked futex/sleep workers and resumes them independently in read-only and writable clones."
check = "test crates/poet-sandbox-engine/tests/machine.rs::clones_resume_parked_workers_in_both_workspace_modes"

[[claim]]
id = "c3"
text = "Speculative session forks adopt results only on exact byte-for-byte call matches from the current turn, stop missed or stale forks without blocking the caller, and run at background priority by default."
check = "test crates/poet-sandbox-consumer/tests/consumer.rs::a_fork_is_adopted_only_for_the_exact_call_it_predicted"

[[claim]]
id = "c4"
text = "Fork budgets enforce fork count, processor, and learned peak-memory limits before launching a clone, reporting fork_budget_exceeded with resource details."
check = "test crates/poet-sandbox-consumer/tests/consumer.rs::a_fork_past_the_count_or_the_processors_of_the_budget_is_refused"

[[claim]]
id = "c5"
text = "LayerWorkspace checkpoints snapshot overlay upper state, list checkpoints, and rewind atomically while preserving the checkpoint and refreshing mtimes."
check = "test crates/poet-sandbox-clone/src/layer/tests.rs::checkpoints_save_list_and_rewind_bash_writes"

[[claim]]
id = "c6"
text = "poet-sandbox session checkpoint/checkpoints/rewind/run, poet-sandbox swarm, poet-sandbox fork, and extended vm session JSONL ops match poet-sandbox schema."
check = "test crates/poet-sandbox-cli/tests/cli.rs::fork_swarm_and_session_protocol_match_schema"

[[claim]]
id = "c7"
text = "Wave-paced swarms bound concurrent in-flight clones, enforce inter-wave cooldowns, compose with caller admission controllers and ForkBudget peak limits, and preserve result ordering and per-clone receipts."
check = "test crates/poet-sandbox-consumer/tests/consumer.rs::a_paced_swarm_bounds_concurrency_enforces_cooldown_and_keeps_order_and_receipts"
+++

# Warm-World Swarms, Speculative Session Forks, Budgets, and CoW Checkpoints

## Current State

`poet-sandbox` provides millisecond warm-world branching and copy-on-write filesystem rewind across both its Rust libraries and CLI:

- **Warm-world keep and parallel swarms (`Session::keep`, `Session::keep_writable`, `Session::swarm`, `poet-sandbox swarm`):**
  - `keep` / `keep_writable` runs a command until it blocks reading empty stdin, snapshots its registers, memory, parked futex/sleep workers (and private layer in writable mode) into the guest scratch directory, and returns a `CloneSource` carrying the snapshot digest and trusted writer identity (protocol 13). Active unparked siblings return `tier_unsupported` (`clones`) without ending the session.
  - `swarm` launches parallel `poet-sandbox-vm-runner --clone` processes sharing the snapshot pages copy-on-write (cutting per-clone memory by >80% at 50 clones and wall time by >50% at 10 clones vs. cold boots). `Session::swarm_paced` (via `SwarmWave` / `WavePacer`) and `Session::swarm_with_admission` (via the `SwarmAdmission` port trait, composable with `poet_budget::WaveGate` without coupling `poet-sandbox` to `poet-budget`) bound in-flight clones and inter-wave cooldowns, check `ForkBudget` against peak concurrency rather than total swarm size, and expose `--max-in-flight` / `--cooldown` (where `--cooldown` requires `--max-in-flight`) on `poet-sandbox swarm` and `max_in_flight` / `cooldown_ms` on `vm session` JSONL `swarm` ops. Each clone has no network, isolates its writes (reported in `CloneEnd` for writable clones without touching the session workspace), and produces its own signed receipt referencing `clone_of`.
- **Speculative session forks (`Session::fork`, `Session::adopt`, `Session::discard`, `poet-sandbox fork`):**
  - One-level speculative clones start asynchronously on predicted byte inputs (default `ClonePriority::Background`, configurable to `Utility` or `Normal`).
  - `adopt(id, call)` returns `Adoption::Matched` with the clone's outcome and signed receipt strictly when `call` matches byte-for-byte and no session command ran since `keep`; otherwise it returns `Adoption::Missed` (`Call` or `Stale`) and asynchronously signals teardown so the caller is not delayed. Forking from an older kept source fails with `fork_stale`; unknown or duplicate IDs fail with `fork_unknown`.
- **Caller-owned fork budgets (`Session::set_fork_budget`):**
  - Bounds concurrent forks by count (`forks`), `processors`, and `memory` bytes, counting all un-waited forks (including missed ones until `discard(&[])` or finish).
  - Memory charge initializes conservatively to the kept state's size and drops to the highest observed completed-fork peak footprint as clones finish. Exceeding any limit fails before launch with `fork_budget_exceeded` naming the resource, limit, and projected usage.
- **CoW layer checkpoints and bash-level rewind (`poet-sandbox session checkpoint|checkpoints|rewind|run`):**
  - `Workspace::checkpoint`, `checkpoints`, and `rewind` snapshot `<copy>/layer/upper` (including whiteouts, opaque/override xattrs, symlinks, and modes) into `<copy>/checkpoints/<name>/` via APFS `clonefile` where supported.
  - `rewind` atomically restores `layer/upper`, clears `layer/work`, bumps restored entry mtimes so `poet-vm`'s incremental refresh observes the rewind, keeps the checkpoint reusable, and cleans up all checkpoints when the kept copy is deleted.
  - `poet-sandbox vm session` JSONL extends plain `{"argv": [...]}` lines with structured `checkpoint`, `rewind`, `keep`, `swarm`, `fork`, `adopt`, and `discard_forks` operations, all documented in `poet-sandbox schema`.

## Rationale & Trade-offs

- **Per-clone receipts and isolated processes over shared-process sequential clones:** separate processes allow true parallel fan-out and independent memory accounting, while separate receipts prevent mixing speculative or competing branch outcomes into the parent session's changeset.
- **Caller-supplied budgets over host free-memory heuristics:** avoids unpredictable refusals based on unrelated host processes; trade-off: the platform's hard VM count ceiling can still surface as `guest_lost` if the caller's `forks` cap exceeds available host VM slots.
- **Overlay checkpoints inside the kept copy over `git stash`:** undoes arbitrary bash writes (including untracked and ignored files and non-Git directories) without ever mutating the host repository.

## Verification

- `c1`–`c2`: `crates/poet-sandbox-consumer/tests/consumer.rs` and `crates/poet-sandbox-engine/tests/machine.rs` verify read-only/writable swarms, parked worker resumption, private clone changesets, and per-clone signed receipts.
- `c3`–`c4`: `crates/poet-sandbox-consumer/tests/consumer.rs`, `crates/poet-sandbox-engine/tests/machine.rs`, and `crates/poet-sandbox-cli/tests/cli.rs` verify exact-match adoption, staleness, cancellation, background priority, `ForkBudget` enforcement, and error schema entries.
- `c5`–`c7`: `crates/poet-sandbox-clone/src/layer/tests.rs`, `crates/poet-sandbox-consumer/tests/consumer.rs`, and `crates/poet-sandbox-cli/tests/cli.rs` verify CoW checkpoint/rewind semantics, wave-paced swarm bounds, and CLI/JSONL schema conformance.

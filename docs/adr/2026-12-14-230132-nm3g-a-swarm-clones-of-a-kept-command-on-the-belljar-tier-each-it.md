+++
id = "chrysopoet/ampoule/nm3g"
area = "design"
needs = ["chrysopoet/ampoule/cz6e", "chrysopoet/ampoule/nbn5"]

[[claim]]
id = "c10"
text = "After refusing a busy sibling, the guest keeps two parked workers and a sleeper and resumes them independently in read-only and writable clones"
check = "test crates/ampoule-belljar/tests/machine.rs::clones_resume_parked_workers_in_both_workspace_modes"

[[claim]]
id = "c8"
text = "Writable clones keep their own added, changed and deleted paths, respect a read-only grant and leave the session workspace unchanged"
check = "test crates/ampoule-belljar/tests/machine.rs::writable_clones_have_private_workspace_changes"

[[claim]]
id = "c9"
text = "Each writable swarm member and adopted fork reports its own changes while the session receipt stays clean"
check = "test crates/ampoule-consumer/tests/consumer.rs::writable_swarm_and_adopted_changes_stay_in_each_clones_receipt"

[[claim]]
id = "c1"
text = "A command that read a grant and waits for its input is kept, and a swarm of clones starts from it at once, each with its own input, seeing what the command read and not the host's later edit; a clone cannot write; a command that ends first is not kept"
check = "test crates/ampoule-belljar/tests/machine.rs::a_swarm_starts_from_clones_of_a_running_world"

[[claim]]
id = "c2"
text = "A swarm of a session gives each clone its outcome and its own receipt, naming the kept state, the session's grants and the kept command, with no change; a failed clone is its own error and the session goes on"
check = "test crates/ampoule-consumer/tests/consumer.rs::a_swarm_of_clones_of_a_kept_command_gives_each_clone_its_own_receipt"

[[claim]]
id = "c3"
text = "A command not kept, or a tier without clones, leaves the session open"
check = "test crates/ampoule-consumer/tests/consumer.rs::a_command_not_kept_or_a_tier_without_clones_leaves_the_session_open"

[[claim]]
id = "c4"
text = "The runner keeps a command with no layer and its standard error with its output, keeps the image it saw past a new pack, leaves no file of a command not kept, and a clone's runner runs the clone with the host's input"
check = "test crates/ampoule-belljar/tests/runner.rs::a_kept_command_is_kept_in_the_scratch_folder_and_a_clone_runner_runs_it_with_its_input"

[[claim]]
id = "c5"
text = "The clone time and the memory of 1, 10 and 50 clones are recorded, every run passed"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-clone-swarm --group clones-1 --require-passed && ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-clone-swarm --group clones-10 --require-passed && ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-clone-swarm --group clones-50 --require-passed"

[[claim]]
id = "c6"
text = "Each of 50 clones holds a peak footprint at least 80 % below each of 50 worlds run from their start"
check = "measurement ampoule-clone-swarm per_clone_mib clones-50 fresh-50"
bound = "{'min_gain_percent': 80}"

[[claim]]
id = "c7"
text = "10 clones started at once end at least 50 % sooner than 10 worlds run from their start one after another"
check = "measurement ampoule-clone-swarm swarm_ms clones-10 fresh-10"
bound = "{'min_gain_percent': 50}"
+++
# A swarm: clones of a kept command on the belljar tier, each its own world with the session's grants

## Context

A swarm is many attempts at one task, each starting from the same warm state: a toolchain with its modules loaded, a harness at its first turn. Booting each from nothing pays the whole start for each one, and each holds its own copy of the same memory. The project's ADR db9u asks that a swarm start from clones of a running world, with the clone time and the memory of 1, 10 and 50 clones recorded.

belljar, another product, keeps a running world, read at its commit `b710b70` on 2026-12-14:

- **`Platform::snapshot(world, path)`** runs a world until its program reads standard input with none left, and writes the world there to a carboy file of extents; it gives the file's digest, the memory kept and the output so far. A program that ends first is `NotPaused`; a world with a busy sibling, or one resuming an existing layer, is `SnapshotRefused`.
- **`World::clone_of(path)`** with the same image and its own input goes on from that point, in any process. The file's pages are in the system's cache once for every clone on the machine; for the guest memory outside a writable layer a clone is charged only the pages it writes.
- **Writable snapshots** carry the used layer pages and open descriptor paths. Each clone copies these into its own scratch space. Both modes preserve workers parked in guest futex waits and sleeps.
- **The platform checks the file's digest** on first open unless it recognizes the identity recorded by the trusted snapshot writer. Belljar compares that identity with current file metadata before use.
- **One VM for each process,** so clones that run at once are in processes of their own.

ampoule's belljar tier runs each command of a guest in a runner process, over one carboy image of the root and the grants, packed again when anything changed ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). A kept copy of a session's workspace has no forks ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)).

## Current State

### The machine port

- **`Guest::keep(command)`** runs a command until it waits for its standard input with none given, and keeps the world there. It gives `KeepOutcome::Kept` with a `CloneSource` (the kept state's digest, the memory kept, the output so far, and the tier's files), or `KeepOutcome::Ended` with the outcome of a command that ended or was not started first. Writes fail in this default mode.
- **`Session::keep_writable` and `Guest::keep_writable`** capture a new private layer. The session remains unchanged. Clones inherit writes made before the wait and each gets a new file to continue in. Read-only grants still refuse writes. A tier without writable clones refuses the request.
- **`Guest::start_clone(source, CloneCommand)`** starts a clone of a source that guest kept, in a process of its own, with its own standard input and a command's time limit and interruption, and returns once it runs. **`CloneRun::wait`** gives how it ended and the memory it held. So many clones run at once, and each is charged on its own.
- **A clone's output is both of its streams together,** as standard output: belljar gives descriptors 1 and 2 as one in both modes.
- **A world that cannot be kept is refused with `tier_unsupported` and the feature `clones`:** on the belljar tier, a command with a sibling outside a guest futex wait or sleep at the input read. The guest goes on.

### What a clone is

- **Each clone is its own world with the session's grants:** the same root and grants as the command saw when it was kept, the same rules, no network on this tier, and nothing of another clone's.
- **Its changeset is its own,** never the session's or another clone's. Read-only clones have none. For a completed writable clone, `CloneRun::wait_with_changes` checks the saved layer against the original image after the runner stops. Swarm and adopted fork receipts list the added, changed and deleted paths under `/work`, including writes before the wait. Directory metadata alone is ignored. A malformed layer or an unsupported workspace node fails the clone. Private files are discarded, so these lists cannot apply the changes.
- **Its receipt is its own** (`Session::swarm`): the session's image, grants, rules, packs and start checks, the kept command with the clone's exit, no boundary decision, its changeset, and `clone_of`, the kept state's digest. The receipt's signed form gains `clone_of` (`ampoule-receipt-19`); a run's or a session's is `null`.
- **A swarm is decided in the core:** `Session::keep` prepares the command as `exec` does (its folder, `PATH`, the non-interactive defaults) and records it in the source; `Session::swarm(source, clones)` starts every clone, then waits for each, and gives each its outcome, its memory and its receipt. A clone that fails is its own error; the others and the session go on. A command not kept, or a tier's refusal, leaves the session open; another error ends it, as for `exec`.

### On the belljar tier

- **The runner keeps the command** with a layer only for writable requests, through the image's `/bin/sh` with its standard error left with its output, in its scratch folder as `kept-N.state`, with a link `kept-N.img` to the image the command saw, so the image stays when the world is packed again after a host's edit or a write. Both go with the guest's folder when it stops, so clones start while the guest that kept them runs.
- **A clone is a runner of its own,** started as `--clone STATE --image IMAGE`, which answers a ping, then runs the clone when the host sends its input. Its peak footprint is the clone's memory.
- **Protocol 13** carries the snapshot writer identity in the keep reply. The guest remembers it and the write mode by state path for this session. Separate request tags identify a writable capture and its writable clones. A clone request with this identity carries seven words before its input. Unknown paths use the ordinary clone request. Both keep the same input limit. Only the trusted host and runner may write the private scratch directory or send these frames.

### What a swarm costs

Measured with ledgerbook (`measurements/sandbox-sessions/swarm.rs`, `measurements/sandbox-sessions/swarm.toml`, measurement `ampoule-clone-swarm`) on a guest that keeps belljar's test program `pause 64`, which fills 64 MiB and waits, with 1, 10 and 50 clones that each write 1 MiB, against as many guests each booted to run the program from its start:

- **The clone time and the memory of 1, 10 and 50 clones are recorded** (claim c5).
- **A clone holds a small part of a world's memory:** 50 clones each hold a peak at least 80 % below a world run from its start (claim c6), since the kept pages are the file's.
- **A swarm ends sooner than as many worlds:** 10 clones started at once end at least 50 % sooner than 10 worlds run one after another (claim c7).
- **Startup** is compared in `measurements/sandbox-sessions/clone-start.toml` for full checks, identity reuse and fresh starts. The comparison excludes creating the snapshot. A clone pays for a full read when its file identity changes.

## Consequences

**Positive**

- N attempts start from one warm state, with the memory of that state paid once for all of them.
- A clone's record says where it came from and what it was allowed, as a run's does.
- What the machine cannot keep is said through one code and a feature.

**Negative**

- The measurements above cover read-only clones. Allow for a copy of the used layer data per writable clone and verification of the private layer before the receipt is returned.
- Each clone restores the worker queue and remaining sleeps independently. A command must park its workers before reading input.
- Each clone starts a new process. A missing or changed identity costs a full check. The guest retains one path and seven words per kept state until shutdown.
- The kept state lives while its guest runs, so a swarm is inside a session; nothing of it is kept on disk after.
- No command of ampoule starts a swarm yet; another product uses the libraries.
- Not verified: Linux and Windows, where belljar has no platform.

## Alternatives considered

- **A clone as a guest of its own** (`Machine::boot_clone`), whose `exec` would take the input. A clone runs one command once, from a point inside it, so `exec`, `check` and `terminal` would have nothing to do. Rejected for one call that starts it and one that waits.
- **Clones run one after another in the runner that kept them.** One platform checks the kept state once, so each clone after the first is fast, but the clones do not run at once and share one process's footprint. Rejected for a swarm; kept in the plan as a runner of many clones.
- **The swarm's clones in the session's receipt.** One record for a session and every attempt would mix the session's changeset with clones that are each judged on their own. Rejected for a receipt for each clone.
- **The keep and the clone as requests of the wire,** which the microVM's agent shared until the microVM was removed (ADR kk9u). The agent would have carried requests it never answered, and the guest image would have changed for them. Rejected for requests of the runner's own.
- **Clones of a kept copy, the forks ADR cz6e removed.** A fork shares a layer with its parent on disk and is applied to it; a clone shares a running world's memory and keeps any writes private. Not taken: a kept copy still has no forks.

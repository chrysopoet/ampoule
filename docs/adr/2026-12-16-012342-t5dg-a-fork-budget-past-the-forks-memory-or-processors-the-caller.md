+++
id = "chrysopoet/ampoule/t5dg"
area = "design"
needs = ["chrysopoet/ampoule/8tu2"]

[[claim]]
id = "c1"
text = "A fork past the budget's count or processors is refused with fork_budget_exceeded naming the resource, the limit and what the forks would hold, starts no clone, and a missed fork counts until the session waits for it"
check = "test crates/ampoule-consumer/tests/consumer.rs::a_fork_past_the_count_or_the_processors_of_the_budget_is_refused"

[[claim]]
id = "c2"
text = "A fork's memory charge is the kept state's memory until a fork has ended, then the largest peak footprint of the forks that ended"
check = "test crates/ampoule-consumer/tests/consumer.rs::a_forks_memory_charge_starts_at_its_source_and_falls_to_what_forks_held"

[[claim]]
id = "c3"
text = "The schema lists fork_budget_exceeded"
check = "test crates/ampoule-cli/tests/cli.rs::the_schema_lists_every_error_code_and_matches_its_snapshot"

[[claim]]
id = "c4"
text = "On the belljar tier, 16, 64 and 112 forks of one session held at once all answered, forks to the machine's limit all answered, and forks under a memory budget all answered; every run passed"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-fork-hold --require-passed"

[[claim]]
id = "c5"
text = "A fork of a kept tool holds little of the session's memory: the median largest peak footprint of one fork is at most 32 MiB in every group"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-fork-hold --require-median-at-most per_fork_mib=32"

[[claim]]
id = "c6"
text = "Under a memory budget of 256 MiB, the forks held at once hold at most 256 MiB by their peak footprints"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-fork-hold --group budget-256 --require-median-at-most forks_mib=256"

[[claim]]
id = "c7"
text = "Forks to the machine's limit stop for the same reason in every run"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-fork-hold --group limit --require-one-value stopped"
+++
# A fork budget: past the forks, memory or processors the caller allows, a fork is refused with its own code

## Context

A session's forks ([ADR 8tu2](2026-12-16-011506-8tu2-a-session-tree-forks-of-a-session-on-predicted-calls-a-resul.md)) each run in a process of their own. A caller that forks on every guess, on a machine with little memory or few processors, can start more forks than the machine holds: the machine swaps, and the session's own commands slow with it. What the machine can give, and how much of it a session may take, is the caller's to know: it may run many sessions, or other work. ampoule knows what each fork it holds costs.

## Current State

- **`Session::set_fork_budget(ForkBudget)`** sets the most a session's forks may hold at once: `forks` (a count), `memory` (bytes) and `processors`. Each is `None` for no limit, and a new session has none.
- **A fork past the budget is refused before it starts** with `fork_budget_exceeded`, which names the resource (`forks`, `memory` or `processors`), the limit and what the forks would hold with it. The session goes on, and the forks held are untouched. The caller decides what to do: discard a fork, wait, or run the call itself.
- **Every fork the session has not waited for counts,** held or missed: a missed fork is told to stop and still holds its process until the session waits for it. `discard(&[])` waits for the missed forks alone.
- **What a fork is charged:**
  - one fork;
  - the world's processors, since a clone runs the world's processors;
  - memory: the largest peak footprint of a fork of this session that ended, which the session learns as forks end; before one has ended, the kept state's memory, the most a fork can hold of pages it did not write. So the charge starts high and falls to what this tool's forks hold on this machine.
- **ampoule depends on no other product for this.** The caller gives the budget, from what it measured or from a product of its own.

### What a machine holds

Measured with ledgerbook (`measurements/sandbox-sessions/hold.rs`, `measurements/sandbox-sessions/hold.toml`, measurement `ampoule-fork-hold`): forks of a kept tool that each hold their process for a time, started at once: 16, 64 and 112 of them, as many as the machine starts, and as many as a memory budget of 256 MiB allows.

- **Every fork answered, in every group** (claim c4).
- **A fork holds little:** its largest peak footprint is at most 32 MiB (claim c5), so memory is not what stops a machine with gigabytes from holding forks.
- **A memory budget holds:** the forks held under 256 MiB hold at most 256 MiB by their peak footprints (claim c6).
- **The machine's limit is the platform's count of virtual machines, not memory.** Past it the platform refuses a new one, and that fork fails with `guest_lost`, the same in every run (claim c7). The count is shared with every other virtual machine on the machine, so how many forks it leaves a session depends on what else runs.

## Consequences

**Positive**

- A caller bounds what speculation takes with three numbers, and is told which one stopped a fork.
- The memory charge comes from forks that ran on this machine, not from a setting.

**Negative**

- The first forks of a session are charged the kept state's memory, more than they hold, so a tight memory budget refuses some forks it would hold until one fork has ended.
- A fork's memory is known only when it ends; a fork that grows past the largest seen is charged less than it holds until then.
- On the belljar tier the platform's count of virtual machines is reached long before memory, and a fork past it fails as a lost guest, not with `fork_budget_exceeded`. A caller that wants the refusal keeps its `forks` budget under that count, less the virtual machines it runs elsewhere. ampoule does not read the count.
- Linux and Windows are not verified: the belljar tier is macOS only.

## Alternatives considered

- **ampoule reads the machine's free memory and refuses past it.** ampoule would decide for every program on the machine with no view of its other work, and the same request would be refused or not by what else runs. Rejected for a budget the caller gives.
- **A fixed memory charge per fork, given by the caller.** A setting that is right for one tool on one machine is wrong for the next. Rejected for a charge the session measures.
- **Queue a fork past the budget until one ends.** A queued guess is late, and a late guess is worth less than the call itself. Rejected for a refusal the caller acts on.

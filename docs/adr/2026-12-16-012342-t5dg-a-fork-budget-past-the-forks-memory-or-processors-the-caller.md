# ADR t5dg: A fork budget: past the forks, memory or processors the caller allows, a fork is refused with its own code

## Context

A session's forks ([ADR 8tu2](2026-12-16-011506-8tu2-a-session-tree-forks-of-a-session-on-predicted-calls-a-resul.md)) each run in a process of their own. A caller that forks on every guess, on a machine with little memory or few processors, can start more forks than the machine holds: the machine swaps, and the session's own commands slow with it. What the machine can give, and how much of it a session may take, is the caller's to know: it may run many sessions, or other work. ampoule knows what each fork it holds costs.

## Decision

- **`Session::set_fork_budget(ForkBudget)`** sets the most a session's forks may hold at once: `forks` (a count), `memory` (bytes) and `processors`. Each is `None` for no limit, and a new session has none.
- **A fork past the budget is refused before it starts** with `fork_budget_exceeded`, which names the resource (`forks`, `memory` or `processors`), the limit and what the forks would hold with it. The session goes on, and the forks held are untouched. The caller decides what to do: discard a fork, wait, or run the call itself.
- **Every fork the session has not waited for counts,** held or missed: a missed fork is told to stop and still holds its process until the session waits for it. `discard(&[])` waits for the missed forks alone.
- **What a fork is charged:**
  - one fork;
  - the world's processors, since a clone runs the world's processors;
  - memory: the largest peak footprint of a fork of this session that ended, which the session learns as forks end; before one has ended, the kept state's memory, the most a fork can hold of pages it did not write. So the charge starts high and falls to what this tool's forks hold on this machine.
- **ampoule depends on no other product for this.** The caller gives the budget, from what it measured or from a product of its own.

### What a machine holds

Measured with ledgerbook (`examples/hold.rs`, `examples/hold.toml`, measurement `ampoule-fork-hold`): forks of a kept tool that each hold their process for a time, started at once.

## Consequences

**Positive**

- A caller bounds what speculation takes with three numbers, and is told which one stopped a fork.
- The memory charge comes from forks that ran on this machine, not from a setting.

**Negative**

- The first forks of a session are charged the kept state's memory, more than they hold, so a tight memory budget refuses some forks it would hold until one fork has ended.
- A fork's memory is known only when it ends; a fork that grows past the largest seen is charged less than it holds until then.
- Linux and Windows are not verified: the belljar tier is macOS only.

## Alternatives considered

- **ampoule reads the machine's free memory and refuses past it.** ampoule would decide for every program on the machine with no view of its other work, and the same request would be refused or not by what else runs. Rejected for a budget the caller gives.
- **A fixed memory charge per fork, given by the caller.** A setting that is right for one tool on one machine is wrong for the next. Rejected for a charge the session measures.
- **Queue a fork past the budget until one ends.** A queued guess is late, and a late guess is worth less than the call itself. Rejected for a refusal the caller acts on.

---
number: 0039
title: "Many worlds at once: measured before anything is added, and when snapshot restore would be reopened"
type: deferred
status: Approved
date: 2026-12-06
amends: []
needs: [0004, 0013, 0024]
---
# ADR 0039: Many worlds at once: measured before anything is added, and when snapshot restore would be reopened

## Context

[ADR 0004](0004-the-sandbox-mechanism.md) gives each run its own microVM, with no warm pool and no snapshot restore. [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md) measured a restore against a boot on the same Mac: 160 ms against 173 ms with libkrun's agent ready, and 1,484 ms against 1,718 ms on the other stacks measured. It concluded that a restore is not faster than a boot, and that saving a world is worth it for the state it keeps, not for speed. libkrun 1.19.8 has no function to save or restore a microVM.

[ADR 0013](0013-the-command-sandbox-against-its-criteria.md) measured one boot at a median of 153 ms (132–201), alone on the machine. [ADR 0024](0024-the-sandbox-session.md) lets one world run many commands, so one agent task costs one boot.

What no ADR has measured is several worlds at once: an agent that tries several attempts in parallel, or several agents on one machine. On a Mac the memory of every world is charged to the model's budget ([ADR 0004](0004-the-sandbox-mechanism.md)), so the cost of N worlds is a time and a memory figure, and neither is known.

## Decision

- **Nothing is added now.** A world is still booted for each run, with no warm pool and no snapshot restore. The decision of [ADR 0004](0004-the-sandbox-mechanism.md) stands.
- **The next step is a measurement, not a feature.** It is one `ledgerbook` spec with concurrent copies (ledgerbook ADR 0024): `copies` = 1, 2, 4 and 8 as its grid, ten repetitions of each, and as each copy `ampoule vm run --json` of `true`, over a workspace of one file, under the policy of [ADR 0013](0013-the-command-sandbox-against-its-criteria.md) (the workspace alone, no host, the base image, 512 MiB, two processors). Each copy reports its world's memory ([ADR 0040](0040-a-vm-run-reports-its-worlds-memory.md)), through a wrapper that prints it as a `ledgerbook` run, and `ledgerbook` sums it over the copies. The time is the copies' own: `copy_time_median` and `copy_time_max`, the whole of a run from its start to its end, boot included.
- **A mechanism is reopened only when a criterion below fails,** and then in a new ADR, with its alternatives measured the same way. The options are the ones [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md) lists: a pool of machines started ahead, and forking a running world (its open question). Either would be a new adapter behind the existing microVM port, so no core changes.
- **Restoring a world is reopened for the state it keeps, not for speed,** and only if the library that boots the world offers to save and restore one, because ampoule does not fork or patch its libkrun.

### Criteria

These are proposed here and set by the owner. They are set before the measurement so that the result decides.

| Criterion | How it is checked |
|---|---|
| At N = 4, the median of `copy_time_median` is at most 2 times its median at N = 1, and every copy passes | `ledgerbook compare` of the groups `4` and `1` on `copy_time_median`, with their spread, and `copies_passed` |
| At N = 8, every copy passes, and none is refused for lack of memory | `copies_passed` of the group `8`, and the reasons of any copy that failed |
| The memory of one world is recorded, as a share of the machine's memory | The world's memory, the median over the copies, at N = 1 and N = 8; no limit is set until it is seen |

The world's memory is the runner's peak footprint on macOS and its peak resident memory on Linux, as [ADR 0040](0040-a-vm-run-reports-its-worlds-memory.md) reports them. Its sum over the copies is an upper bound of what the worlds held at one time.

If all three hold, nothing is built and this ADR is closed by the measurement. If the first fails, the reopening ADR starts from the figure that failed.

**Measured** (ledgerbook, measurement `many-worlds`, 2026-12-06, this Mac: Apple M5 Pro, 24 GiB, 15 cores; release build with [ADR 0040](0040-a-vm-run-reports-its-worlds-memory.md); the `base` image 3aeb9e5a; a workspace of one file; ten runs per group after one warm-up; every copy a `vm run --json` of `true`; spec and policy in `measurements/adr-0039/`). Median and range:

| N | `copy_time_median` (ms) | `copy_time_max` (ms) | `copies_passed` | World's peak footprint, median of the copies (MiB) | Sum over the copies (MiB) |
|---|---|---|---|---|---|
| 1 | 207 (194–227) | 207 (194–227) | 1 of 1, every run | 83.2 (82.8–85.8) | 83 |
| 2 | 209 (201–223) | 217 (210–231) | 2 of 2, every run | 83.0 (82.3–84.5) | 166 |
| 4 | 229 (220–244) | 236 (227–245) | 4 of 4, every run | 83.0 (82.2–84.6) | 332 |
| 8 | 273 (266–291) | 291 (284–299) | 8 of 8, every run | 82.9 (82.9–83.7) | 667 |

- **N = 4 against N = 1:** 1.10 times the median (229 against 207 ms); `compare` finds the difference within the noise. The criterion (at most 2 times, every copy passing) **holds**.
- **N = 8:** every copy of every run passed, none refused; 1.32 times the median of N = 1, and the spreads do not overlap. The criterion **holds**.
- **The memory of one world** is 83 MiB of footprint for a command that returns at once, 0.34% of this machine's memory; eight worlds sum to 667 MiB, 2.7%. It does not grow with N. A world whose command fills its 512 MiB holds more; the figure is a floor, not a size.

All three hold, so nothing is built, and this ADR is closed by the measurement. The figures agree with [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)'s measurement of the bare mechanism (`sandbox-density`: libkrun, eight microVMs ready in 210 ms against 129 ms for one, about 106 MiB of resident memory each): a whole run, with its copies, relay, checks and receipt, keeps the same shape.

**Not verified:** Linux and Windows, where the VM sandbox has not run; N above 8; a world that uses its memory.

## Consequences

**Positive**
- A decision on parallel worlds rests on the product's own figures, not on a design taken from another project.
- The product gains no adapter or image change until a measurement asks for one. Its only code is the report of a world's memory ([ADR 0040](0040-a-vm-run-reports-its-worlds-memory.md)), which a user needs too.

**Negative**
- Parallel worlds stay unmeasured until the step is run.
- If the criteria fail, the work moves to a later ADR.

## Alternatives considered

- **Snapshot restore now.** Rejected: [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md) measured it no faster than a boot, and the library has no function for it.
- **A pool of machines started ahead.** Rejected for now: each idle machine takes memory, which on a Mac comes from the model, and no figure shows that a boot is too slow.
- **A process or namespace world instead of a VM, for density.** Rejected: it gives up the boundary [ADR 0004](0004-the-sandbox-mechanism.md) chose a VM for.

## Open questions

- **Whether N = 8 is the right ceiling** for a developer's machine, or whether a larger N is worth measuring.

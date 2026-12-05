---
number: 0003
title: "A stopped service reports the memory of every process of its group, not only its own"
type: piece
status: Approved
date: 2026-12-04
amends: [0001]
needs: [0001]
---
# ADR 0003: A stopped service reports the memory of every process of its group, not only its own

## Context

[ADR 0001](0001-ampoule-product.md) reports the memory of a service's own process: its peak resident memory, and on macOS its lifetime peak physical footprint. A service that starts the program holding the memory hides it. A helper that confines an engine and waits for it is such a service: measured, the helper reported 1.9 MiB while the engine it started held gigabytes. Every sandbox that starts the program through a helper or a launcher has this shape.

The kernel keeps a lifetime peak for each process, not for a group. What each system keeps for a process that is still running:

| System | A running process's lifetime peak |
|---|---|
| macOS | Its physical footprint (`ri_lifetime_max_phys_footprint`, from `proc_pid_rusage`). Not its resident memory |
| Linux | Its resident memory (`VmHWM` in `/proc/<pid>/status`) |
| Windows | Its working set (`PeakWorkingSetSize`) |

Checked on macOS: ampoule, as the parent, reads the lifetime peak footprint of an engine running under an App Sandbox helper, in the helper's process group.

A figure sampled while the service runs would miss a peak between samples, which the products that use ampoule have rejected for their measurements.

## Decision

- **`stop` also reports the group.** Just before the stop signal, ampoule lists the processes of the service's group (its process group on Unix, its job on Windows) and reads each one's lifetime peak. `Stopped` gains:
  - `group_peak_memory`: the sum of the lifetime peak resident memory of those processes, on Linux and Windows. `None` on macOS, which keeps no such peak for a running process.
  - `group_peak_footprint`: the sum of their lifetime peak physical footprints, on macOS. `None` on every other system.
- **A sum of peaks.** Each process's peak is exact; their sum is an upper bound of the group's peak, and equals it when the processes peak at the same time or one holds nearly all of the memory, as an engine under a helper does.
- **The processes running at the stop.** A process that ended before it, or left the group (with `setsid`), is not counted. Both are documented with the fields.
- **A process that cannot be read is left out of the sum,** and the figure says how many were: `Stopped` gains `group_unread`, the number of processes of the group that ended or refused between the listing and the reading. The figure is never made up.
- **The service's own figures do not change.** `peak_memory` and `peak_footprint` stay as ADR 0001 says, so a caller that wants the service's own process keeps it.
- **A dropped handle** stops the service as before and reports nothing.
- **The fake `Program` of the testkit** reports the group figures it is given, and the contract covers them: a service that starts a child which holds memory reports a group figure at least as large as the child's.

## Consequences

**Positive**
- A caller measures an engine under a helper, a launcher or a sandbox as it runs, with no change to how the engine is started.
- The figures are exact peaks of each process, not samples.

**Negative**
- On macOS only the footprint is known for the group, and on Linux and Windows only resident memory, so the group has a different figure on each system. Each is absent, never zero, where it is not known.
- A process that peaked and ended before the stop is missed.
- Listing the group reads every process of the machine on Linux (`/proc`), once, at the stop.

## Alternatives considered

- **Sampling the group while it runs.** It sees a process that ends early, but misses a peak between samples. Rejected, as the products that use ampoule rejected it.
- **The largest single process instead of the sum.** It hides memory spread over several processes. Rejected: the sum is the honest upper bound, and equals the largest when one process holds the memory.
- **A Linux cgroup's peak (`memory.peak`).** Exact for the whole group, but it needs a delegated cgroup, which a user's session does not always have, and there is nothing like it on macOS. Not adopted; it may replace the sum on Linux where a cgroup is available.
- **The Windows job's peak (`PeakJobMemoryUsed`).** Exact for the job, but it is committed memory, not the working set, so it would mean something else than on Linux. Rejected for now.

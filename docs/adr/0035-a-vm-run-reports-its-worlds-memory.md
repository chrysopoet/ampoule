---
number: 0035
title: "A VM run reports the memory its world held"
type: piece
status: Approved
date: 2026-12-06
amends: [0007, 0021]
needs: [0003, 0021]
---
# ADR 0035: A VM run reports the memory its world held

## Context

A VM's memory is held by the runner, the process that `ampoule-krun` starts as a service and in which libkrun runs the guest ([ADR 0003](0003-the-command-sandbox.md)). When a guest stops, ampoule's supervisor returns that service's `Stopped`: on macOS the runner's lifetime peak footprint and the sum of its group's, on Linux and Windows its peak resident memory and the sum of its group's. `Guest::stop` drops it, so a run and a sandbox session say nothing of what their world cost.

The native sandbox already reports the same figures (`native run --json`). The VM sandbox should too: a measurement of many worlds at once needs the memory of each world, and on a Mac that memory comes from the model's budget ([ADR 0002](0002-the-sandbox-mechanism.md)), so a user deciding how many worlds to run needs it as well. Nothing outside ampoule can read it: the runner has ended, and been reaped by the run, before the run's own process ends.

## Decision

- **`Guest::stop` returns the world's usage,** a domain type `Usage` of `ampoule-sandbox` with `peak_memory`, `peak_footprint`, `group_peak_memory` and `group_peak_footprint`, in bytes, each as `Stopped` defines it, `None` where the system gives none. The krun adapter returns its runner's `Stopped`; the fake machine returns the figures its test gives it.
- **`Session::finish` and `Sandbox::run` return it with the `Run`**, as `Run::usage`. A sandbox session that ends by a failure reports no usage, as it reports no changes.
- **`vm run --json` prints it** as `usage`: `peak_memory_bytes`, `peak_footprint_bytes`, `group_peak_memory_bytes` and `group_peak_footprint_bytes`, the names `native run --json` uses. `vm session`'s `finished` event has the same `usage`. Without `--json`, the report on standard error adds the world's peak memory, as `native run` does. `ampoule schema` describes the field.
- **The usage is not in the receipt.** A receipt says what was allowed and done, and is signed ([ADR 0016](0016-signed-receipts.md)); a memory figure varies from run to run and proves nothing about access.

## Consequences

**Positive**
- Every VM run says what its world cost, on every system, with the figures the native sandbox already gives.
- A measurement of many worlds reads each world's memory from the run itself, which a measurement sums.

**Negative**
- The `Guest` port changes, so every machine adapter and the fake change with it.
- The memory reported is the runner's group at its stop: a process that ended before is not counted.

## Alternatives considered

- **The caller reads the run's process group at its end.** Rejected: the runner has been reaped by then, so the group holds only the run's own process.
- **The usage in the receipt.** Rejected: see above.
- **Sampling the runner while the world runs.** Rejected: it misses a peak between samples.

## Open questions

- None for this piece.

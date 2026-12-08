---
number: 0011
title: "The command sandbox against its criteria: the Egress contract, the costs measured, and a relay that no longer polls"
type: piece
status: Approved
date: 2026-12-05
amends: []
needs: [0003, 0005, 0009]
---
# ADR 0011: The command sandbox against its criteria: the Egress contract, the costs measured, and a relay that no longer polls

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0003](0003-the-command-sandbox.md) sets the criteria of the command sandbox. Before this piece:

- **The `Egress` port had no contract.** `Workspace` and `Machine` have one that the fake and the real adapter pass; `Egress` had a fake that took no requests, and the relay had tests of its own.
- **The costs were measured on the spikes, not on the product.** The boot, the relay and the clone had figures from the spikes behind [ADR 0002](0002-the-sandbox-mechanism.md) only.
- **Three criteria need a task the image cannot run:** the task of spike 1 (`cargo test` of a Rust project in the guest, at most 25% slower than on the host), the changeset exact in 100 of its runs, and the secret scan over 100 runs. The image has no toolchain ([ADR 0004](0004-the-guest-image-is-reproducible.md) leaves which toolchains it ships open).

## Decision

### The Egress contract

- **`ampoule-testkit` has `egress_contract!`:** a relay with no requests closes with no decisions; an allowed host is answered and recorded as allowed, with its path and no query; a host that is not allowed gets `403` with `egress_denied` and is recorded as denied; what `decisions` says while open is what `close` returns; an egress that cannot listen fails with `egress_failed`. The cases send plain HTTP to the relay's Unix socket, as the guest's forwarder does, so they run on Unix.
- **The fake relay answers by the rules.** `FakeEgress` listens on a Unix socket of its own, answers each request with the core's decision (`200`, or `403` with the core's body), records it, and contacts no host.
- **`ampoule-relay` passes the same contract,** against a stand-in host on this machine.

### The costs, measured through the product with ledgerbook

Workspace `ampoule`, on the developer's Mac, release builds, 20 runs per cell after 2 warm-up runs. The spec of each is recorded with its runs.

| Criterion (ADR 0003) | Measurement | Result | Met |
|---|---|---|---|
| A boot until the agent answers, 250 ms median at most | `sandbox-boot`, observation `boot`, a measurement program (`ampoule-krun`'s example `boot`) | median 153 ms (132–201) | yes |
| A request through the relay, 2 ms median at most | `sandbox-relay-cost`: 201 requests to a refused host, less the same loop starting a process | after the fix below: within the noise, at most about 0.3 ms a request | yes |
| A clone and a changeset of 100 ms at most for a project's workspace | `sandbox-cost`: `ampoule sandbox run -- true`, this repository's sources (125 files) less a workspace of one file | 13 ms more (272 against 258 ms median) | yes |

The whole of `ampoule sandbox run -- true` takes 258 ms median (235–274) with a workspace of one file. With a workspace of 26,020 files (483 MB) it takes 2.30 s: a large workspace costs about 2 s to copy, read and remove. No criterion covers it; it is an open question below.

### A relay that no longer polls

- **The first measurement of the relay failed its criterion:** 6.4 ms a request beyond starting a process (1,734 against 446 ms median for 201). The relay's listener was non-blocking and slept 5 ms when no connection waited, so each request waited for the next poll.
- **The listener now blocks in `accept`,** and `close` wakes it with a connection of its own, which is not served. A failed accept still waits 5 ms before it tries again. The relay's tests and the contract pass, and the measurement above is after the fix.

### Left for the toolchain piece

The task of spike 1, the changeset in 100 of its runs, and the secret scan over 100 runs need an image with a Rust toolchain. They are built with the piece that decides which toolchains the image ships, and stay criteria of the command sandbox until then.

## Consequences

**Positive**
- All three ports have a contract that their fakes and their adapters pass.
- The boot, relay and clone criteria are measured on the product, and met.
- A relay request is about twenty times quicker than before.

**Negative**
- Three criteria are still not checked, until the image has a toolchain.
- A workspace of tens of thousands of files costs seconds a run.
- The fake relay is a real socket server now: more code in the testkit, and Unix only.

## Alternatives considered

- **A contract that sends no requests,** so the fake could stay without a socket. It would leave the relay's answers and decisions, the port's whole behaviour, outside the contract. Rejected.
- **Timings in the run's output,** so the command itself reports where the time goes. Useful, but it changes the output's shape for a measurement only. Rejected for now; the measurement program gives the figures without it.
- **Polling with a shorter sleep.** Still a delay on every request, and a busy thread. Rejected.

## Open questions

- **The cost of a large workspace:** where the 2 s for 26,000 files go (the two snapshots, the changeset, the removal), and whether a copy should be read in parallel or removed in the background. Measured with ledgerbook before any change.
- **Which toolchains the image ships,** which the remaining three criteria wait for.

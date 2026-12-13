+++
id = "k5dm"
title = "The command sandbox against its criteria"
date = 2026-12-05
needs = ["cz6e"]
amends = []
supersedes = []
+++
# ADR k5dm: The command sandbox against its criteria

## Context

[ADR cz6e](../1-product/cz6e-ampoule-product.md) sets the criteria of the command sandbox. Before this piece:

- **The `Egress` port had no contract.** `Workspace` and `Machine` have one that the fake and the real adapter pass; `Egress` had a fake that took no requests, and the relay had tests of its own.
- **The costs were measured on the spikes, not on the product.** The boot, the relay and the clone had figures from the spikes behind [ADR cz6e](../1-product/cz6e-ampoule-product.md) only.
- **Three criteria need a task the image cannot run:** the task of spike 1 (`cargo test` of a Rust project in the guest, at most 25% slower than on the host), the changeset exact in 100 of its runs, and the secret scan over 100 runs. The image has no toolchain ([ADR cz6e](../1-product/cz6e-ampoule-product.md) leaves which toolchains it ships open).

## Decision

### The Egress contract

- **`ampoule-testkit` has `egress_contract!`:** a relay with no requests closes with no decisions; an allowed host is answered and recorded as allowed, with its path and no query; a host that is not allowed gets `403` with `egress_denied` and is recorded as denied; what `decisions` says while open is what `close` returns; an egress that cannot listen fails with `egress_failed`. The cases send plain HTTP to the relay's Unix socket, as the guest's forwarder does, so they run on Unix.
- **The fake relay answers by the rules.** `FakeEgress` listens on a Unix socket of its own, answers each request with the core's decision (`200`, or `403` with the core's body), records it, and contacts no host.
- **`ampoule-relay` passes the same contract,** against a stand-in host on this machine.

### The costs against their criteria

The boot, the relay and the clone are measured through the product and met their criteria: a boot until the agent answers in 250 ms median at most, a request through the relay in 2 ms median at most, and a clone with its changeset in 100 ms at most. The results, their specs and their spreads are in [the evidence](../../evidence/2026-12-05-k5dm-the-command-sandbox-against-its-criteria.toml).

A large workspace is covered by no criterion. Where its time goes is left open in [ADR 3yj8](../2-design/3yj8-a-workspace-read-by-several-threads.md).

### A relay that no longer polls

- **The first measurement of the relay failed its criterion:** its listener was non-blocking and slept when no connection waited, so each request waited for the next poll. The figures are in the evidence.
- **The listener now blocks in `accept`,** and `close` wakes it with a connection of its own, which is not served. A failed accept still waits 5 ms before it tries again. The relay's tests and the contract pass, and the measurement above is after the fix.

### Left for the toolchain piece

The task of spike 1, the changeset in 100 of its runs, and the secret scan over 100 runs need an image with a Rust toolchain. They are built with the piece that decides which toolchains the image ships, and stay criteria of the command sandbox until then.

## Consequences

**Positive**
- All three ports have a contract that their fakes and their adapters pass.
- The boot, relay and clone criteria are measured on the product, and met.
- A relay request is far quicker than before.

**Negative**
- Three criteria are still not checked, until the image has a toolchain.
- A workspace of tens of thousands of files costs seconds a run.
- The fake relay is a real socket server now: more code in the testkit, and Unix only.

## Alternatives considered

- **A contract that sends no requests,** so the fake could stay without a socket. It would leave the relay's answers and decisions, the port's whole behaviour, outside the contract. Rejected.
- **Timings in the run's output,** so the command itself reports where the time goes. Useful, but it changes the output's shape for a measurement only. Rejected for now; the measurement program gives the figures without it.
- **Polling with a shorter sleep.** Still a delay on every request, and a busy thread. Rejected.

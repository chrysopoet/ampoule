---
number: 0052
title: "A detected Rust project brings gcc as its linker"
type: piece
status: Approved
date: 2026-12-07
amends: [0051]
needs: [0019, 0051]
---
# ADR 0052: A detected Rust project brings gcc as its linker

Approved by the owner on 2026-12-07, who chose this option among the three below.

## Context

[ADR 0051](0051-a-workspace-policy-from-the-projects-toolchains.md) names a Rust project's `rust` pack in its first policy, and says `gcc` is never detected, because a C project has no file that says so. But Rust on Linux links through the system's C compiler: `cargo build` and `cargo test` call `cc`, and the `rust` pack has none. Another product's agent, given the Rust pack in the VM, found `cargo` and `rustc`, and then could not link: `linker 'cc' not found`.

The catalog's `gcc` pack writes `bin/cc`, with `gcc`, `c++`, `g++`, `ar` and `ranlib` ([ADR 0019](0019-toolchain-packs.md)).

## Decision

- **A detected `rust` also brings `gcc`,** at the catalog's newest version for the architecture, shown by the same file as `rust`, as its linker. The policy's comment says so.
- **`gcc` alone is still not detected:** a C project still has no file that says so. Only a project that needs a linker gets one.
- **When the catalog has no `gcc` for the architecture,** `rust` is named alone, as before.

## Consequences

- A Rust project's first policy builds and tests in the VM with no editing.
- The policy names one more pack, which is fetched on its first run.

## Alternatives considered

- **Measure first, decide the linker later.** Rejected by the owner: the comparison would measure an agent that cannot run its tests.
- **The person adds `gcc`.** Rejected by the owner: a Rust project would fail at its first build, with a message about a linker the person did not know was needed.

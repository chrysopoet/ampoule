---
number: 0053
title: "The supervisor moves to sequester, a product of its own; ampoule is the sandbox only"
type: decision
status: Approved
date: 2026-12-07
amends: [0001, 0041]
needs: [0001]
---
# ADR 0053: The supervisor moves to sequester, a product of its own; ampoule is the sandbox only

## Context

[ADR 0001](0001-ampoule-product.md) made the supervisor ampoule's core, so other products could start programs through it before the sandbox existed, and rejected a product of its own for it, because it would need value alone. Since then ampoule has become two sandboxes, a relay, toolchain packs and signed receipts, while the supervisor stayed two small crates. A product that needs only supervision, such as a measurement product, is tied to the sandbox's repository, stage, versions and publish criteria; and the crate called `ampoule` is not a sandbox.

The supervisor is now **sequester**, a product of its own (sequester ADR 0001). Its field check found the value alone that ADR 0001 asked for: one library that stops a whole tree, waits for readiness and reports the tree's memory, the same on macOS, Linux and Windows, which no alternative gives together. Its rules, decided here in ADRs 0001 and 0041 and in ADRs that left with the supervisor, are stated in sequester ADR 0002, which it keeps.

## Decision

- **ampoule is the sandbox only.** The crates `ampoule` and `ampoule-process` are deleted, with the fake program and the `Program` contract of `ampoule-testkit`. Their code lives on in sequester's `sequester`, `sequester-process` and `sequester-testkit`, unchanged, so two implementations do not live on.
- **ampoule depends on sequester** through a path dependency while both are developed side by side, and a git tag once sequester is stable:
  - `sequester` (the `Program` port, `Start`, `Service`, the errors) in the core of the sandbox and in each adapter that starts a program: `ampoule-sandbox`, `ampoule-krun`, `ampoule-appsandbox`, `ampoule-landlock`, and `ampoule-receipt` for the errors it records.
  - `sequester-process` only where programs start for real: `ampoule-vm` and the command.
  - `sequester-testkit` in `ampoule-testkit`, whose `FakeConfiner` runs sequester's fake program, and in the tests of the native adapters.
- **The dependency test covers sequester's crates too.** A sandbox crate that took the process adapter would fail it.
- **`ampoule run` is removed,** with its output in the schema. A program is supervised with `sequester run`. The command's error codes stay as they were: the sandbox's commands start programs too.
- **The golden path is the VM sandbox:** `ampoule policy init`, then `ampoule vm run`. Its smoke test runs it in a real microVM, and is ignored by default with the other real runs, which need libkrun, the image and the hypervisor entitlement.
- **ADR 0001's tier changes.** ampoule depends on sequester, so sequester is public before ampoule. A product that needs only supervision depends on sequester, never on ampoule.

## Consequences

**Positive**
- A product that starts programs takes a small supervisor, without a sandbox's repository, stage or publish criteria.
- ampoule's crates, command and golden path are all about the sandbox.
- The dependency test now also keeps the process adapter out of the sandbox's core.

**Negative**
- A breaking change: `ampoule run`, its `run` output and the crates `ampoule` and `ampoule-process` are gone. A caller moves to `sequester run` and to the sequester crates.
- ampoule builds with sequester checked out beside it, as it does with workroom.
- The golden path's smoke test is no longer in the 5-minute group: it needs a real microVM.

## Alternatives considered

- **Keep the supervisor in ampoule.** No move, but the costs above stay. Rejected.
- **Keep `ampoule run` as a thin call to sequester.** A second way to do the same job, which the principles forbid. Rejected.
- **A golden path that needs no microVM,** such as `ampoule schema`. It runs everywhere, but shows nothing of what ampoule is for. Rejected.

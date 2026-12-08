---
number: 0014
title: "The engine sandbox on macOS: a pool of App Sandbox helpers that ampoule makes, signs and reuses"
type: piece
status: Approved
date: 2026-12-05
amends: []
needs: [0001, 0002, 0003]
---
# ADR 0014: The engine sandbox on macOS: a pool of App Sandbox helpers that ampoule makes, signs and reuses

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0002](0002-the-sandbox-mechanism.md) runs an engine on macOS under the App Sandbox, in a helper of ampoule's own, signed ad hoc with the entitlements the engine needs, from a pool of bundle identifiers whose containers are emptied and reused. The engine sandbox is its second piece. The spikes before that choice found:

- Under the helper, the engine and every process it starts cannot read the home folder or `/tmp`, cannot write outside the container, and cannot connect out; llama.cpp and MLX run at host speed, with the GPU.
- The App Sandbox runs programs only from the helper's own folder, so the engine's files go beside the helper. The model goes into the container.
- A container cannot be removed, so helpers come from a fixed pool of bundle identifiers.
- A helper signed wrongly runs unconfined, silently, so the helper proves it is confined before it runs anything.

Checked for this piece (2026-12-05):
- **An engine copied into a signed `.app` bundle runs,** but the bundle's seal is then broken (`codesign --verify` fails). A program beside a bare helper, whose `Info.plist` is embedded in the binary, runs and breaks nothing.
- A program outside the helper's folder is refused (`Operation not permitted`).

## Decision

### What a caller asks for

The core of the sandbox (`ampoule-sandbox`) gains the engine's types and a port:

| Item | Is |
|---|---|
| `EngineRequest` | `engine` (the folder of the engine's files), `program` (a path inside it), `args`, `files` (names and host paths of what the engine reads, such as a model), `read_only` (absolute folders it may read in place, such as an interpreter's install), `serves` (whether it listens on a TCP port of the loopback) |
| `Confiner` | The port: `start(request) -> Box<dyn ampoule::Service>`, the engine running confined |
| `EngineRequest::validate` | The rules: `program` is relative and stays inside `engine`; each file's name is letters, digits, `.`, `_` and `-`, used once; each `read_only` folder is absolute; the folders exist |

- **An argument may name a file by `{files}`,** which the adapter replaces by the folder where the files are, in the container, so the engine is given paths it can open.
- **The engine runs as a service** of the supervisor: its state, its memory, its standard error's tail, its stop, and the memory of its group at the stop (now sequester's, [ADR 0053](0053-the-supervisor-moves-to-sequester.md)), which counts the engine under the helper.
- **Stopping or dropping the service empties the slot** and gives it back to the pool.

### The macOS adapter: `ampoule-appsandbox`

- **A helper, `ampoule-cell`,** is a small binary: it refuses to run anything unless it is confined (a listing of the user's real home folder, which ampoule names to it, must be refused), and then becomes the engine (`exec`), so the engine is the helper's process and inherits its sandbox.
- **Its `Info.plist` is embedded in the binary** with a placeholder bundle identifier of fixed length. Each slot's helper is a copy whose placeholder is replaced by the slot's identifier, `org.chrysopoet.ampoule.cell.<profile>.<slot>`, and signed ad hoc with the slot's entitlements: `app-sandbox`, `network.server` when the engine serves, and a read-only exception for each `read_only` folder.
- **A profile is a set of entitlements.** Its name is the first eight hex digits of the SHA-256 of its entitlements, so helpers with the same entitlements share a pool, and another set makes another pool.
- **A pool has four slots,** in `~/.chrysopoet/ampoule/cells/<profile>/<slot>/` (not per project). A slot is taken by locking a file in it; a run waits up to 30 seconds for a free slot, then fails with `sandbox_unavailable`. A slot is made the first time it is needed: the helper is copied, patched, signed, and run once with `/usr/bin/true` to create its container.
- **A start empties the slot's container** (`~/Library/Containers/<identifier>/Data`), clones the engine's folder beside the helper and the files into the container's `files` folder (with `cp -c`, through the supervisor), and starts the helper with the engine's program and arguments.
- **Codesign and `cp` run through the supervisor's `Program` port,** so the adapter starts no process of its own.

### The command

`ampoule engine run --engine DIR [--file NAME=PATH]... [--read-only DIR]... [--serves] [--json] -- PROGRAM [ARGS...]` runs the engine confined, in the foreground, until it exits or Ctrl-C, and then reports how it ended and the peak footprint of its group. `PROGRAM` is relative to `DIR`.

### Errors

The sandbox's codes: `policy_invalid` for a request that breaks a rule above, `sandbox_unsupported` on a system without the engine sandbox (Linux and Windows, until their ADRs), `sandbox_unavailable` when a helper cannot be made or signed, refuses to run because it is not confined, or no slot is free in time, and `workspace_clone_failed` when the engine or a file cannot be cloned.

### Criteria

- **Confinement, on this Mac (opt-in tests that make helpers):** the engine cannot read the home folder or `/tmp`, cannot write outside its container, and cannot connect out; it can read its files and the `read_only` folders, and serve on the loopback when it serves; a child of the engine is confined as well.
- **The self-check:** a helper signed without the App Sandbox refuses to run its program (exit 125).
- **The pool:** after 20 starts, two at a time, the profile has at most four containers; a slot's container holds nothing of the run before it.
- **The core:** the rules of `EngineRequest` with unit tests, and a fake `Confiner` in the testkit, with a contract that the fake and the adapter pass.
- **An engine at host speed** is not measured again here: the spikes before [ADR 0002](0002-the-sandbox-mechanism.md) measured llama.cpp and MLX under the same helper.

## Consequences

**Positive**
- An engine on macOS runs with the least access it needs, at host speed, and its memory is measured as before.
- The pool keeps the number of containers fixed, per set of entitlements.

**Negative**
- The helper's binary is patched for each slot: a placeholder in a binary is a convention, and a test pins it.
- Each set of entitlements has a pool of its own, and its containers stay for good.
- Signing is ad hoc: a downloaded build needs a Developer ID and notarisation (ADR 0002).
- Linux and Windows have no engine sandbox until their ADRs.

## Alternatives considered

- **The engine inside a signed `.app` bundle.** It runs, but breaks the bundle's seal. Rejected.
- **Sign the bundle again after the engine is copied in.** Signing an engine of hundreds of megabytes takes seconds at each run, and a new signature on an existing container may make macOS ask the user. Rejected.
- **The helper starts the engine as a child, and forwards signals.** It needs signal handling in the helper. Rejected: the helper becomes the engine, and the supervisor stops it directly.
- **A pool of helpers built with a different bundle identifier each at build time.** The number of slots and profiles would be fixed when ampoule is built. Rejected.

## Open questions

- **MLX's read-only exception** is given as `read_only` folders by the caller; which folders an MLX install needs is the caller's to find, as the spike did.
- **The pool size** is fixed at four; whether a caller sets it is decided when one needs more.

---
number: 0049
title: "The VM sandbox is composed by a library, ampoule-vm, and the command calls it"
type: piece
status: Approved
date: 2026-12-06
amends: [0003, 0007]
needs: [0003, 0007, 0028, 0036, 0046, 0047, 0048]
---
# ADR 0049: The VM sandbox is composed by a library, ampoule-vm, and the command calls it

## Context

The core's `Sandbox` takes its adapters from its caller ([ADR 0003](0003-the-command-sandbox.md)): a cloner, a machine, an egress, an image check, a disk writer and the build the image's agent must report. A real run also needs the workspace found and held, the policy read, the base image fetched on first use ([ADR 0028](0028-the-image-fetched-on-first-use.md)), the packs fetched and checked beside the boot ([ADR 0036](0036-toolchain-versions-resolved-on-the-users-machine.md)), the runner found beside the program, and the receipt key read.

All of that is in the command, in `ampoule-cli/src/vm.rs` (`prepare`, `fetch_image`, `ensure_packs`, `with_sandbox`), read on 2026-12-06. The product rules say the logic another caller needs is in a library and the command is an adapter. Another product that runs a project in ampoule's VM can call none of it, and would have to copy about 250 lines that decide where things are and in which order they are fetched: two compositions that drift.

## Decision

- **A library crate, `ampoule-vm`,** composes the real adapters and holds the order of the work. The command's `vm run`, `vm session`, `vm shell` and `kept` call it and only parse, ask and print.
- **What it offers:**

| Item | What it does |
|---|---|
| `Vm::new(locations, runner)` | The composition for one machine: ampoule's locations and the runner's path. `Vm::here(interrupted)` finds both as the command does, the runner beside the running program. |
| `Vm::prepare(dir, policy, progress)` | Finds the workspace of `dir` (it never creates one: asking is the caller's), reads the policy as [ADR 0048](0048-a-policy-for-each-workspace.md) decides, fetches the base image and the packs that are missing, and returns a `Prepared`: the request, the packs' background check and the workspace. Nothing is downloaded when the policy is refused. |
| `Prepared::add` | Lets the caller add what it needs that no person writes in a policy: read-only grants and host sockets ([ADR 0047](0047-a-host-socket-as-a-grant.md)), checked by the same rules. It cannot remove or widen what the policy grants. |
| `Vm::open(prepared)` / `Vm::open_kept(id, prepared)` | Holds the workspace, composes the adapters, waits for the packs' check before the first command, and returns a `VmSession` that owns all of it and gives the core's `Session` and its `Changes` ([ADR 0046](0046-a-kept-copy-applied-and-reverted-many-times.md)). Dropping it ends the session and releases the hold. |
| `Vm::kept()` | The store of kept copies of the workspace's folder. |
| `Vm::sign(&receipt)` | Signs a receipt with this machine's key. |

- **Progress is reported to a callback,** `Progress`, with each event as data (fetching the image, a pack, its size); the library writes nothing to standard error. The command prints the events.
- **Its errors are one enum with a code each,** from the same table as the command's codes, so a caller decides on the code. A library error names no flag and no command; the command adds what to do next.
- **Its tests use the real adapters** where they can run anywhere (the cloner, the image check, the store with a fake download), and the real VM in ignored tests, as `ampoule-krun`'s are. The consumer crate gains a test that runs a sandbox session through `ampoule-vm` alone, never through the command.
- **No logic moves out of the core.** What is decided (the policy's rules, a grant's checks, the changeset) stays where it is; `ampoule-vm` only composes and orders.

### Criteria

| Criterion | How it is checked |
|---|---|
| The command's `vm` and `kept` modules hold no fetch, no adapter and no path rule: they call `ampoule-vm` | Review, and a test of the dependency graph: `ampoule-cli` uses no adapter crate for the VM directly |
| A consumer runs a sandbox session, applies its changes and signs its receipt through `ampoule-vm` alone | A real-VM consumer test (ignored by default) |
| A refused policy downloads nothing; a missing image is fetched once; a pack's mismatch is refused before the first command | Tests with the fake download |
| A caller's addition cannot remove or widen a grant of the policy | Unit tests of `Prepared::add` |
| Every public item is documented, and every error has a code in the schema | `missing_docs` with clippy; schema snapshot |

Checked on 2026-12-07: the command's `vm run`, `vm session`, `vm shell` and `kept` call `ampoule-vm`, and the architecture test allows the command no adapter of the VM sandbox (`ampoule-clone` is a test-only dependency, for a test that makes a kept copy); a real-VM consumer test runs a session through `ampoule-vm` alone, with a read-only grant the product adds, applies its changes and verifies its signed receipt; the command's 15 real-VM tests pass on it. As built: `Vm::packs` is called by the command before it makes a workspace, so a pack the catalog lacks still makes none (ADR 0020), and `prepare` checks it again; the location errors' codes moved into `ampoule-data` (`DataError::code`), so the command and the library give one mapping; the library's messages for a missing image or runner no longer name `image/build`.

## Consequences

**Positive**
- Another product runs a project in ampoule's VM with the same composition as the command, and gets each fix with it.
- The command shrinks to parsing, asking and printing, as the product rules want.

**Negative**
- One more crate, which depends on every adapter of the VM sandbox. A product that wants only the core still takes the core alone.

## Alternatives considered

- **Leave the composition in the command, and document it** for others to copy. Two compositions that drift. Rejected.
- **Put it in `ampoule-sandbox`.** The core would depend on every adapter, against the product's shape. Rejected.
- **Another product calls the command.** A product is used through its libraries, never by running its command. Rejected.

## Open questions

- None for this piece.

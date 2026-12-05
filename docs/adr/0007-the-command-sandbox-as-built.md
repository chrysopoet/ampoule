---
number: 0007
title: "The command sandbox as built: what changed from ADR 0005, and why"
type: piece
status: Approved
date: 2026-12-05
amends: [0001, 0005]
needs: [0005, 0006]
---
# ADR 0007: The command sandbox as built: what changed from ADR 0005, and why

## Context

[ADR 0005](0005-the-command-sandbox.md) fixed the interface, the crates, the command, the errors and the criteria of the command sandbox. Building the first pieces showed where it was wrong, or where it did not foresee a need. Approved decisions are not edited (organisation ADR 0000, in the chrysopoet repository), so each change is recorded here, with its reason. Nothing here changes the mechanism ([ADR 0004](0004-the-sandbox-mechanism.md)).

## Decision

### Crates and dependencies

- **`ampoule-sandbox` depends on `ampoule`.** It uses `NotStarted` for the outcome of a start, and will use `Execution` for `Sandbox::run`. It still knows no system.
- **`ampoule-krun` does not depend on `ampoule-process`.** ADR 0005 had it depend on the supervisor to start the runner. An adapter that depends on another adapter breaks the architecture principles. The caller gives the `Program` to `KrunMachine::new`, and the tests give it `ampoule-process`.
- **`ampoule-agent` has `unsafe` code,** in its `sys.rs`: signals, reaping and the vsock socket. The rule of [ADR 0001](0001-ampoule-product.md) is amended accordingly (below).
- **Platform-only dependencies are under `cfg(unix)`,** and the architecture test counts them. On Windows the crates that need Unix build empty, not with unused dependencies.
- **`ampoule-relay` depends on `ampoule-sandbox` only,** as ADR 0005 says, and is empty on Windows.

### Unsafe code

- **ADR 0001 is amended:** the only crates with `unsafe` are the platform adapters, each keeping it in a small module with a comment on each block: `ampoule-process`, `ampoule-clone`, `ampoule-krun` and `ampoule-agent`. A test lists them, and fails on any other.

### Ports

- **Workspace:** `Cloner::clone_workspace` makes a `Workspace`, which has `root`, `changes`, `apply` and `discard`. `apply` takes no argument: it applies what the copy changed, so a caller cannot apply a changeset that was not checked.
- **Machine:** `Machine::boot(world)` returns a `Guest`, with `check`, `exec` and `stop`. `boot` alone is not a guest that may run a command. `boot_checked` validates the world, boots, runs the start checks, and stops a guest that fails them. Callers use `boot_checked`; `boot` is the adapter's part of it.
- **Egress:** `Egress::open(rules)` returns a `Relay`, with `address`, `decisions` and `close`. The rules (`EgressRules`) are checked when made: a binding to a secret that is not given, or to a host the rules do not allow, is refused.
- **The rules are in the core.** The decision for a host, what is substituted in a request, and the body of a refusal are pure functions of the rules. The relay reads and writes bytes.

### World

- **`World` has `relay: Option<PathBuf>`.** The guest reaches the relay at vsock port 6000 of the host, which libkrun passes to that Unix socket. Without a relay the guest has no way out at all. ADR 0005 did not name the relay in the world, and the runner needs it on its command line.

### Errors

- **The codes differ from ADR 0005's table in three ways.**
  - `image_mismatch` is not built. The digest is checked by the build script ([ADR 0006](0006-the-guest-image-is-reproducible.md)); ampoule does not check the digest of the image it boots yet. That check is open, as ADR 0006 says.
  - `workspace_changed`, which ADR 0005 left open, is built: an apply refuses with it before writing anything.
  - `workspace_failed` (an I/O failure on a workspace) and `egress_failed` (a relay that cannot listen, exit code 1) are added.
- **Bodies of answers carry their own codes.** The relay answers `403` with `egress_denied` (ADR 0004), `400` with `bad_request`, and `502` with `upstream_unreachable`. These are answers to the guest, not errors of the library, and are listed here so that a caller reading them knows the set.

### Guest

- **`vinit` mounts the granted folders** from `AMPOULE_MOUNTS`, and removes the `dummy0` interface that the guest kernel creates. The start checks accept only the loopback interface, so an interface the kernel makes on its own is removed, not allowed.
- **The agent's check ignores the root.** The root of the guest is a virtio-fs mount too; it is the image, not a grant.

### Relay

- **One request per connection.** The forwarded head says `Connection: close`, and the relay closes the connection after the answer.
- **Decisions hold no value.** A decision holds the host, the path without its query, whether it was allowed, and how many placeholders were replaced. The rules' `Debug` and a decision's never show a secret.
- **The socket path must be under 100 bytes,** because the Unix socket path limit on macOS is 104.
- **The guest side is the agent's.** With `AMPOULE_RELAY` set, the agent listens on `127.0.0.1:8080` and carries each connection to vsock port 6000, byte for byte. Commands in the guest get `HTTP_PROXY` and `http_proxy` pointing there. A proxied request is in absolute form, which the relay reads and forwards in origin form.

## Consequences

**Positive**
- The adapters depend only on the core and on each other's ports, and the architecture test checks it.
- A guest that fails a start check cannot run a command, and a world with a bad rule is refused before anything starts.
- A secret is never in a decision, a receipt or a debug print.

**Negative**
- Four crates have `unsafe` code, and each needs review on its own.
- The relay carries plain HTTP only, and no guest can reach it until the guest side is built.
- Two codes and three answer bodies are added to what ADR 0005 listed. They are in the schema only once the command exists.

## Alternatives considered

- **Edit ADR 0005 in place.** Rejected: an approved ADR is not edited to change its decision.
- **Keep `ampoule-krun` on `ampoule-process`.** Rejected: an adapter does not depend on another adapter.
- **The relay socket given to the machine as an argument to `boot`.** Rejected: it is part of the world's network, and `boot_checked` should see it with the rest.

## Open questions

- **The image digest at run time:** when and how ampoule checks it, which ADR 0006 leaves open.
- **HTTPS through the relay:** a command's HTTPS requests fail, since the relay carries plain HTTP only. ADR 0004 names the checks that decide it.
- **The relay on Windows:** it needs a named pipe or a TCP port on loopback with a token, and is not decided.

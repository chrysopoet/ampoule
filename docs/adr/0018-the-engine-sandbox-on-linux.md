---
number: 0018
title: "The engine sandbox on Linux: Landlock for files, TCP and scopes, and seccomp for the sockets Landlock does not cover"
type: piece
status: Approved
date: 2026-12-05
amends: []
needs: [0004, 0017]
---
# ADR 0018: The engine sandbox on Linux: Landlock for files, TCP and scopes, and seccomp for the sockets Landlock does not cover

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0004](0004-the-sandbox-mechanism.md) runs an engine on Linux in that system's native sandbox, under the policy of macOS: its own files and the model read-only, a folder of its own to write, the GPU devices, serving on the loopback, and no network out. It leaves the mechanism to this ADR, and names Landlock with namespaces and seccomp. [ADR 0017](0017-the-engine-sandbox-on-macos.md) gives the interface: an `EngineRequest` and the `Confiner` port.

Checked on 2026-12-05, in the Linux container the cross-system check uses (kernel 7.0, arm64):
- **Landlock is there, at ABI 8.** Since ABI 4 it limits TCP bind and connect by port, and since ABI 6 it scopes abstract Unix sockets and signals to the sandbox.
- **Unprivileged user namespaces are refused** (`unshare(CLONE_NEWUSER)`: not permitted), as on many hosts and in every default container. A design that needs them could not be tested here and would fail where they are off.
- **Landlock does not cover UDP or raw sockets,** nor sockets made through `io_uring`.

## Decision

- **A new adapter, `ampoule-landlock`,** implements `Confiner` on Linux, and refuses every start elsewhere as `sandbox_unsupported`.
- **A helper, `ampoule-confine`,** confines itself and then becomes the engine (`exec`), as `ampoule-cell` does on macOS. It refuses to run anything (exit 125) unless every restriction below is in force:
  - **Landlock, at ABI 6 at least, as a hard requirement.** Every file access of ABI 6 is handled. Allowed: read and execute in the engine's folder; read in the system's folders a program needs (`/usr`, `/lib`, `/lib64`, `/bin`, `/sbin`, `/etc`), in each file and `read_only` folder of the request, and in `/proc/self`; read and write in the run's own folder and in the devices `/dev/null`, `/dev/zero`, `/dev/random`, `/dev/urandom`, and the GPU's (`/dev/dri`, `/dev/nvidia*`, `/dev/kfd`) where they exist. Nothing else.
  - **TCP:** every connect is refused. A bind is allowed only when the engine serves; Landlock limits ports, not addresses, so a serving engine may bind any port, as `network.server` allows on macOS.
  - **Scopes:** abstract Unix sockets and signals stay inside the sandbox.
  - **seccomp:** a socket of the internet families that is not a stream (UDP, raw), a packet socket, and `io_uring_setup` are refused with `EACCES`.
- **No copies.** Landlock allows paths where they are, so the engine runs from its folder and reads its files in place. A run has a folder of its own, under `~/.chrysopoet/ampoule/engine-runs/`, with `files/` (a link to each file, under its name, which `{files}` names), and `home/`, the engine's `HOME` and `TMPDIR`. It is removed when the engine stops.
- **The environment** is `PATH`, `HOME` and `TMPDIR` only.
- **The command** `ampoule engine run` uses this adapter on Linux, with the helper beside the binary.
- **No namespaces.** They need privileges the design cannot count on.

### Criteria

Tests that run on Linux, in the container of the cross-system check:
- The engine reads its file through `{files}`, writes in its `HOME`, and cannot read a file outside its grants, write outside its folder (`/tmp`), list `/root`, or read another process's `/proc` entry.
- A TCP connect, even to the loopback, is refused; a UDP socket is refused; a serving engine binds a port, and one that does not serve cannot.
- A helper on a system without Landlock ABI 6 refuses to run (checked by asking the helper to require more than the kernel has).
- The engine contract of the testkit passes.

## Consequences

**Positive**
- Engines on Linux are confined with the policy of macOS, without privileges, and without copying the model.
- The confinement is tested for real on every cross-system check.

**Negative**
- A kernel older than Landlock ABI 6 (Linux 6.12) cannot run engines confined; the start is refused, never run unconfined.
- A serving engine may bind any port on any address of the machine.
- `/etc` is readable, as programs need it, and holds whatever the system put there.
- Not verified on a Linux machine with a GPU: the device grants are written, not run.

## Alternatives considered

- **User, network and mount namespaces.** A private network and file system view, but they need unprivileged user namespaces, which the test container and many hosts refuse. Rejected.
- **bubblewrap or a container runtime as the helper.** A program the product would depend on at run time, and namespaces again. Rejected.
- **Copying the engine and the files, as on macOS.** Nothing on Linux needs it. Rejected.
- **seccomp for the whole policy.** It cannot tell one path from another. Rejected: Landlock does the files.

## Open questions

- **UDP and raw sockets in Landlock,** if a later ABI covers them, would replace the seccomp filter.
- **A GPU host** to run the device grants on.

---
number: 0002
title: "How the sandbox mechanism is chosen: what any mechanism must meet, the options so far, and how the choice is made"
type: deferred
status: Proposed
date: 2026-12-04
amends: []
needs: [0001]
---
# ADR 0002: How the sandbox mechanism is chosen: what any mechanism must meet, the options so far, and how the choice is made

## Context

[ADR 0001](0001-ampoule-product.md) builds the supervisor first and the sandbox after it. The sandbox needs a mechanism on each system, and no option found so far meets every need on every system:

- **macOS** has one mechanism that confines any program with a policy given at each start, Seatbelt. Its public ways in, `sandbox-exec` and `sandbox_init`, are deprecated. The owner rejects them.
- **Linux** has Landlock for files and TCP. Landlock alone lets UDP through, so turning the network off also needs a network namespace or a seccomp filter. Kernels differ in which Landlock ABI they have.
- **Windows** has no mechanism chosen.
- **Two kinds of program are confined, with different needs.** A command an agent runs (a build, a test, a tool) needs a policy that changes with each run, such as the workspace, and runs the system's own programs. An inference engine needs the GPU, and its grants are fixed: its model folder, its private folder, and a local socket.

Earlier measurements with Seatbelt on macOS found:
- a model ran about 15 times slower without grants for the GPU's shader caches;
- hiding the metadata of the home folder matters, but hiding all metadata breaks `cargo`, `git`, `ls` and `python3`;
- starting a program cost about 16 ms against 5.6 ms without the sandbox (median of 30).

These hold for any mechanism that runs the program on the host.

## Decision

The mechanism is not chosen here. This ADR fixes what any mechanism must meet, and how the choice is made.

### What any mechanism must meet

- **Deny by default.** A policy names what is allowed, never what is denied, so a forgotten path is denied.
- **A denial is a typed error,** with a constant identity, so a caller can tell it from a failure.
- **The policy is ampoule's own type,** and has no system's words in it. Each system's mechanism is one adapter.
- **A sandbox wraps the supervisor.** It is an adapter that adds a confinement to a start of the `Program` port ([ADR 0001](0001-ampoule-product.md)), so the core and the process adapter never depend on it. The mechanism decides whether the confinement rewrites the command line, runs a step in the child before the program starts, or runs the program somewhere else, such as a virtual machine.
- **The same behaviour on every system,** as organisation 0006-compatibility.md requires. A difference that comes from the platform is documented. A system with no mechanism refuses with a typed error and never runs a program unconfined in silence.
- **No deprecated interface,** and no mechanism that needs a grant from a vendor that a user who installs ampoule cannot get.
- **Library first.** Another product uses the sandbox through ampoule's library crates. A mechanism that needs a helper program installed beside the library states it in the ADR that chooses it.

### How the choice is made

- **Options are compared on:** the cost to start a program and to run one more command; the memory a sandbox holds; whether the GPU works inside; whether it runs the system's own programs; the privilege and signing it needs; whether one mechanism serves all three systems; and what a project must ship for it, such as a kernel or a disk image.
- **The costs are measured, not assumed,** with ledgerbook, on the developer's machine, before an option is chosen.
- **Commands and engines may get different mechanisms,** if no option serves both.
- **More options are considered before the choice.** The list below is what has been looked at so far, not a closed list.
- **Each system's mechanism is chosen in its own ADR,** which amends this one, with its experiments and their results.

## Consequences

**Positive**
- The supervisor is not held up by the choice of a mechanism.
- Every option is judged against the same needs and the same measurements.

**Negative**
- ampoule has no sandbox, and so little value alone, until a mechanism is chosen and built.
- The choice may end with two mechanisms, one for commands and one for engines, and so more code to keep.

## Alternatives considered

Looked at so far. None is chosen or rejected for good, except where it says so.

| Option | Systems | Policy at each start | GPU | Runs the system's own programs | Needs | Notes |
|---|---|---|---|---|---|---|
| **Seatbelt** (`sandbox-exec`, `sandbox_init`) | macOS | Yes | Yes | Yes | Nothing | **Rejected by the owner:** its interfaces are deprecated |
| **App Sandbox,** in a signed helper that starts the program | macOS | No: the grants are fixed when the helper is signed | Yes | Yes, if a program it starts inherits the sandbox (not yet checked) | A Developer ID signature | A candidate for engines, whose grants are fixed |
| **Endpoint Security** | macOS | Yes | Yes | Yes | An entitlement Apple must grant, root, a system extension | Not reachable for a user who installs ampoule |
| **Landlock, with a network namespace or seccomp** | Linux | Yes | Yes | Yes | A kernel with Landlock ABI 4 or later; user namespaces for the network namespace | A candidate for Linux; whether it works in the Linux container of the cross-system check is not known |
| **A Linux virtual machine per task** (Apple's Virtualization framework or Containerization on macOS, KVM on Linux, the Host Compute Service under WSL2 on Windows), with only granted folders shared and no network device | All three | Yes | No | No: Linux programs only | Apple silicon and a recent macOS; a kernel and a disk image that the project builds, pins and ships | One mechanism for commands everywhere; engines stay outside it |
| **libkrun,** a virtual machine library with its kernel shipped as a library | macOS, Linux | Yes | Through Vulkan, at a cost not measured | No: Linux programs only | The hypervisor entitlement on macOS; the kernel's licence | A way to build the option above for two systems with one adapter; no Windows support known |
| **Firecracker** | Linux | Yes | No | No | `/dev/kvm` | No shared folders (no virtio-fs), so a workspace cannot be shared |
| **A macOS virtual machine** | macOS | Yes | Limited, speed not known | Only what is installed inside | A macOS image | At most two at once under the licence; heavy |
| **WebAssembly (WASI)** | All three | Yes | No | No: WebAssembly programs only | A runtime | Cannot run `cargo`, `git` or `python3`. **Rejected** for commands |
| **Restricted token, AppContainer and a job object** | Windows | Yes, with access lists on each granted path | Not checked | Yes | Nothing | A candidate for Windows |
| **Windows Sandbox** | Windows | Partly | Not checked | Only what is installed inside | Windows Pro or Enterprise | Heavy |
| **A pool of virtual machines started ahead, with copy-on-write disks** | All three | Yes | No | No | As for a virtual machine per task, and the memory of each idle machine | An optimisation of a virtual machine per task, adopted only if measurements show a cold start is too slow. On a Mac, idle machines take memory from the model |

## Open questions

- **Which options to add to the list** before the choice. Open to anyone; the owner decides when the list is complete.
- **Whether a program started by an App Sandbox helper stays confined.** An experiment answers it.
- **The cost of a Linux virtual machine on macOS:** the time to start one and run a command, the time for one more command, its memory, and a build over a shared folder against the host. Measured with ledgerbook.
- **Whether engines are confined on macOS,** and how, if no option gives the GPU and a supported interface. Decided by the owner.
- **Windows.** Its mechanism, and whether one exists that meets the needs above.
- **The network for commands that need it,** such as fetching dependencies: a proxy on the host that the policy grants, or none.

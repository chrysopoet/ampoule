---
number: 0005
title: "The command sandbox: its interface, crates, command, errors, guest image and criteria"
type: piece
status: Approved
date: 2026-12-05
amends: [0001]
needs: [0001, 0004]
---
# ADR 0005: The command sandbox: its interface, crates, command, errors, guest image and criteria

## Context

[ADR 0004](0004-the-sandbox-mechanism.md) chooses the mechanism for commands: a libkrun microVM over a copy-on-write clone of the workspace, a host relay for the network, placeholders for secrets, and a changeset and a receipt for each run. It says commands are the first piece to build, and leaves open what the piece looks like. This ADR fixes that: the interface, the crates, the command, the errors, the guest image and the criteria. The engine sandbox, HTTPS in the relay and the signing of receipts are not in it.

## Decision

**Stage:** incubating, as [ADR 0001](0001-ampoule-product.md) says.

### Interface

A run is made of three behaviours that can each be replaced, so each is a port in the core:

| Port | Does | Methods |
|---|---|---|
| `Workspace` | Holds a clone of the caller's folder | `clone`, `changes`, `apply`, `discard` |
| `Machine` | Boots a guest that has no network device, and runs commands in it | `boot`, `check`, `exec`, `stop` |
| `Egress` | Carries a guest's request to a host the policy allows | `open`, `close` |

- **The decisions are in the core.** Whether a host is allowed, which placeholder is replaced where, what the start checks require, and what a receipt holds are decided by the core alone. The adapters clone, boot and carry, and decide nothing ([ADR 0004](0004-the-sandbox-mechanism.md), architecture principles).
- **Domain types:** `Policy`, `Grant` (a folder and `ReadOnly` or `ReadWrite`), `Host`, `SecretBinding` (a name and the hosts it may go to), `Changeset` (the paths added, changed and deleted), `Decision` (a host and allowed or denied), `StartChecks`, and `Receipt`. No libkrun, file system or HTTP type crosses a port.
- **One call for a caller:** `Sandbox::run(policy, workspace, command) -> Run`. A `Run` holds the `Execution` of [ADR 0001](0001-ampoule-product.md), the `Changeset` and the `Receipt`. The caller then calls `apply` or `discard` on the run's workspace; dropping the run discards it, so no path forgets to.
- **Secrets enter by name.** A `Policy` names a secret and the hosts it is bound to. The value is given to `run` separately and is never part of a `Policy`, a `Receipt` or an error. The type has no `Debug` or `Display` that prints it.

### Crates

Each is its own build unit, named under organisation ADR 0001. The supervisor crates are unchanged, and a user of them never builds one of these.

| Crate | Is | Depends on |
|---|---|---|
| `ampoule-sandbox` | The core of the sandbox: the types, the three ports, `Sandbox::run`, the policy and receipt rules, the changeset rules, the errors | `ampoule` |
| `ampoule-wire` | The messages between host and guest agent over vsock, and their encoding | nothing |
| `ampoule-agent` | The guest's first process: runs the commands it is sent and returns their output and exit code. A static Linux binary | `ampoule-wire` |
| `ampoule-krun` | The adapter of `Machine` on libkrun, with the unsafe calls into it. It starts the VM in a runner process that ampoule supervises as a service, so the group's memory (ADR 0003), the stop and the drop work as for any program | `ampoule-sandbox`, `ampoule-wire`, `ampoule-process` |
| `ampoule-clone` | The adapter of `Workspace` on the file system: `clonefile` on macOS, reflink on Linux, block cloning on ReFS, and a copy where none exists. The unsafe calls into the system | `ampoule-sandbox` |
| `ampoule-relay` | The adapter of `Egress`: the host process the vsock connects to, plain HTTP | `ampoule-sandbox`, `ampoule-wire` |

- **`ampoule-testkit` gains** a fake `Workspace`, `Machine` and `Egress` that can fail on demand (cannot clone, cannot boot, a failed check, a lost guest, a refused host), and the contract each port's adapters pass.
- **`ampoule-consumer` gains** tests that run a command in a sandbox with the fakes, and with the real adapters where the machine has them, using only the library crates.
- **Every library crate** has `#![warn(missing_docs)]`, and the dependency test lists these crates. `ampoule-agent` is a binary that no crate depends on, and `ampoule-sandbox` takes no adapter.
- **ADR 0001 is amended:** its statement that `ampoule-process` is the only crate with `unsafe` becomes "the platform adapters have it": `ampoule-process`, `ampoule-krun` and `ampoule-clone`. Each keeps it in a small module, with a comment on why each block is sound.
- **Pieces are built in this order,** each with its tests and each leaving the supervisor working: `ampoule-sandbox` with `ampoule-clone` and the changeset; then `ampoule-wire`, `ampoule-agent` and `ampoule-krun`; then `ampoule-relay`; then the receipt. A piece that changes a decision here gets its own ADR.

### The command

The sandbox is a noun with the verb `run`, as the project's command-line rules shape it:

`ampoule sandbox run --workspace DIR --policy FILE [--timeout D] [--apply] [--json] -- PROGRAM [ARGS...]`

- **`--policy FILE`** is a JSON file: the grants, the hosts the relay allows, and the secrets with the hosts each is bound to. Without the flag it reads standard input. `ampoule schema` prints its schema, generated from the parser's field names and kinds, and the help text says so. The default policy grants the workspace read-write and nothing else, and allows no host.
- **A secret's value** comes from the environment variable `AMPOULE_SECRET_<NAME>`, never from a flag, so it is not in the process list or in a shell history.
- **The changeset** is printed, and the clone is discarded. With `--apply` the changeset is applied to the workspace first. The command asks no question, so a script never waits.
- **`--json`** prints the execution, the changeset and the receipt, in the shape `schema` prints. The receipt never holds a secret value or a header value.
- **Exit codes:** the project's table. A refused request (an invalid policy, a sandbox that this system does not offer) is 2, and a failure of the machine is 1. The command's own exit code is in the output, not in the exit code of `ampoule`.

### Errors

Each is a case a caller matches, with its code from one table that generates the code, the list `schema` prints and the test examples. Libraries carry no flag or command.

| Code | Means | Exit |
|---|---|---|
| `policy_invalid` | The policy does not parse, or names a folder that does not exist, or a secret with no value | 2 |
| `sandbox_unsupported` | This system or architecture has no sandbox yet (Windows before a released libkrun backend, Windows on ARM) | 2 |
| `sandbox_unavailable` | The system has it but it is off or missing (no hypervisor, the Windows Hypervisor Platform off, libkrun not found). The detail names what | 1 |
| `image_mismatch` | The guest image's digest is not the pinned one | 1 |
| `workspace_clone_failed` | The workspace could not be cloned or copied | 1 |
| `start_check_failed` | A guest has a network interface, a mount that is not a grant, or an agent of another build. The detail names which. Nothing ran | 1 |
| `guest_lost` | The guest ended or stopped answering before the command ended | 1 |

- **A host that the policy does not allow is not an error.** The guest gets the 403 with `egress_denied` from [ADR 0004](0004-the-sandbox-mechanism.md), and the decision is in the receipt.
- **A command never runs unconfined** when a code above is returned.

### The guest image

- **The image is the root disk of the guest:** Alpine 3.22 from a Docker image pinned by digest, the toolchain a task needs, and `ampoule-agent` as `/sbin/vinit`'s first process, as in the spikes ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)).
- **It is built by a script** that takes the pinned digest and the agent binary and writes the disk and its SHA-256. The pin is in the repository, and ampoule refuses an image whose digest is another (`image_mismatch`).
- **It lives in** `~/.chrysopoet/ampoule/images/<sha256>/`, per the project's data directory rule. ampoule clones it for each run, and never writes to it.
- **The toolchain is the caller's choice,** so the image is an input of a run, and its digest is in the receipt. Which toolchains ampoule ships is not decided here.
- **libkrun and libkrunfw** are linked dynamically, at the versions in the repository's pin, as [ADR 0004](0004-the-sandbox-mechanism.md) says.

### Criteria

Set before the work, and measurable. The figures come from the spikes in [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md), with a margin, and are measured with ledgerbook.

- **Contract:** each adapter of `Workspace`, `Machine` and `Egress` passes the same contract as its fake. The `Machine` contract includes every start check failing on its own, and a guest killed mid-command.
- **Changeset:** exact in a generated test of added, changed, deleted and renamed files, files whose modification time was put back, and empty files. Exact in 100 of 100 runs of the task of spike 1.
- **Secrets:** in 100 runs, 0 occurrences of the real value in the VM process's memory and in its disk, with a positive control that finds the placeholder.
- **Network:** a request to a host not allowed never reaches the upstream, in every run, and its decision is in the receipt.
- **No device:** every start check passes on a normal start and fails on a guest with a network device added by a test double.
- **Cost, on the developer's Mac:** a boot until the agent answers of 250 ms median at most (spike: 104 ms); a request through the relay of 2 ms median at most (spike: 0.47 ms); a clone and a changeset of 100 ms at most for the spike's workspace (spike: 20 and 25 ms).
- **The task of spike 1** passes in the guest, and is no more than 25% slower than on the host.
- **Publish:** as [ADR 0001](0001-ampoule-product.md), and the sandbox is documented as not verified on Windows.

### Tests and systems

| Group | What |
|---|---|
| CI only, and Local 5 min | Everything with the fakes, the changeset and the policy properties, the schema snapshot, and the clone adapter's tests |
| Local 5 min (macOS) | The `Machine` and `Egress` contracts on libkrun, the start checks, and the secret scan. They need the hypervisor entitlement |
| Local 30 min | The task of spike 1 and the cost measurements |

- **macOS** runs every test above.
- **Linux** runs the fake tests and the clone adapter's tests in the container. The libkrun tests need KVM, which the container on a Mac does not give, so the sandbox on Linux is built and linted, **not verified**, until a Linux machine runs them.
- **Windows** is built and linted only, as [ADR 0004](0004-the-sandbox-mechanism.md) says.
- **Fuzz:** the policy parser, and the `ampoule-wire` decoder, which reads what a guest sends and so is untrusted input.
- **Security:** a test that the relay forwards a placeholder only in the `Authorization` header and only to a bound host, and that no log line holds a header value.

## Consequences

**Positive**
- A caller or a test can replace the machine, the file system or the network by one adapter, and the policy rules are tested without a VM.
- The supervisor stays small: a product that needs only supervision builds none of these crates.
- A secret has one type with no way to print it, from the command to the relay.
- Every error has a code a caller can act on, and the receipt records every decision.

**Negative**
- Six new crates, and a guest image that is built and pinned.
- Three crates have `unsafe`, not one.
- The libkrun tests run only where there is a hypervisor, so Linux is unverified from a Mac.
- The relay is plain HTTP until the HTTPS ADR.

## Alternatives considered

- **One `Sandbox` port that holds the clone, the VM and the relay.** Simpler to name, but an adapter would hold the policy logic, and a test could not fake one part. Rejected: group logic by function, and adapters decide nothing.
- **The relay inside `ampoule-krun`.** It would save a crate. Rejected: the relay does not depend on libkrun, and it must be tested and replaced alone.
- **libkrun called in the caller's own process.** `krun_start_enter` takes over the process and does not return. Rejected: a runner process that ampoule supervises keeps the caller alive and gives the memory figure and the stop for free.
- **A flag on `ampoule run` (`--sandbox`).** Fewer words, but it would make one command two shapes, one with a policy and a workspace. Rejected: `ampoule sandbox run` has its own input and output, and `run` stays the supervisor.
- **The policy on the command line.** Rejected: it is structured, and a long command line is hard to review. The secret never goes there.
- **The image built on first use.** Rejected: a start would need the network, and the image would not be pinned.

## Open questions

- **The image build script** is mechanical work. The principles say to ask before creating a tool, so the owner decides whether it is a tool in `tools/` or a script in this repository.
- **Where libkrun and libkrunfw are found:** a Homebrew install, a copy beside the binary, or a setting `AMPOULE_LIBKRUN`. It is decided with `ampoule-krun`, with the distribution ADR.
- **Which toolchains the image ships,** and how a caller brings its own.
- **The memory and CPU of a guest,** and whether a policy sets them. The spikes used 512 MiB.
- **Applying a changeset** that conflicts with a change made in the workspace while the run went on. The first version refuses, and the code for it is `workspace_changed`, to be added to the table when built.
- **A measurement product as a user of the sandbox.** It runs commands under the supervisor only, and ampoule does not ask it to confine them: a confined run is not comparable with a host run (a different memory figure, the cost of a boot and of shared folders), the GPU does not reach the microVM, and the commands it runs are written by its user. An opt-in for commands that nobody reviewed, such as a specification an AI model wrote, is that product's decision and its own ADR. A result of a confined run would carry that as a condition, so it is never compared with a host run by accident. This waits for the sandbox of this ADR to exist.

---
number: 0004
title: "The sandbox mechanism: a libkrun microVM for commands over a copy-on-write workspace, and the App Sandbox for engines"
type: decision
status: Approved
date: 2026-12-04
amends: [0002]
needs: [0001]
---
# ADR 0004: The sandbox mechanism: a libkrun microVM for commands over a copy-on-write workspace, and the App Sandbox for engines

## Context

[ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md) sets what any mechanism must meet, lists the options, and holds the measurements behind this choice: the costs of the microVM options on the same Mac, and the four spikes that test the recommended design. This decision chooses the mechanism for commands on every system and for engines on macOS, and says what stays open. Engines on Linux and Windows stay open.

## Decision

The solution in brief: commands run in a libkrun microVM over a copy-on-write workspace, with a host relay for the network and placeholders for secrets, and every run returns a changeset and a receipt. Engines run in each system's own native sandbox, under one policy that all systems share: the App Sandbox on macOS, from a pool of helpers. The engine mechanisms of Linux and Windows are chosen in their own ADRs. Commands on Windows use the same microVM once a release of libkrun has its Windows backend, and are refused until then.

**Stage:** incubating, as [ADR 0001](0001-ampoule-product.md) says.

### The world a command runs in

- **A command runs in a libkrun microVM.** libkrun is the only virtual machine monitor. On macOS it runs on Hypervisor.framework, on Linux on KVM, and on Windows on the Windows Hypervisor Platform (WHP), through the same adapter, with the same guest image and agent.
- **The guest has no network device,** only the host folders the policy grants, and a root disk that ampoule clones for each run. The toolchain and the system are on the root disk. The workspace comes in over virtio-fs.
- **Each run has its own VM,** which ends with the run. There is no warm pool and no snapshot restore for commands.
- **The guest's first process is ampoule's agent.** It runs the commands it is sent over vsock and returns their output and exit code.
- **Each start checks the guest before the command runs:** no network interface, mounts equal to the grants, and the agent's build identity. A failed check ends the run with an error. Nothing runs in a guest that failed its checks.

### Writes are a changeset

- **Before a run, the workspace is cloned copy-on-write** (APFS `clonefile` on macOS; reflink or overlay on Linux; block cloning on ReFS or a Dev Drive on Windows). Where the file system cannot clone, as on NTFS, the workspace is copied, which costs more for a large workspace. The guest writes to the clone, never to the original.
- **When the run ends, ampoule reports the changeset:** the files added, changed and deleted. A change is found by change time, which a program cannot set, so a change with its modification time put back is still found.
- **The caller applies, discards or reads the changeset.** Discarding the clone undoes the run.
- **Runs may start from one base,** for example several attempts at one task. Each has its own clone.

### The network is a relay, or nothing

- **A guest reaches a host only through the relay,** a process of the host that the VM's vsock connects to. libkrun's implicit network device is always off.
- **The relay allows a request only to a host the policy names.** Any other host gets a typed reply, HTTP 403 with `{"code": "egress_denied", "host": ...}`, and the request is not sent.
- **A secret is a placeholder in the guest.** The policy binds a secret to hosts. The guest's environment holds a placeholder. For an allowed host, the relay replaces the placeholder with the real value in the `Authorization` header only, on the way out. A placeholder anywhere else is forwarded unchanged.
- **The relay never logs a header value or a secret.** Its log holds the host, the path, the decision, the number of substitutions and the times.
- **HTTPS is not decided here.** Inspecting TLS to substitute a placeholder in an HTTPS request needs the checks [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md) names (the SNI, the destination's DNS answer, the `Host` header). It gets its own ADR.

### Receipts

- **Each run returns a receipt:** the digests of the policy and of the base image, the grants, every network decision, the changeset, and the results of the start checks.
- **How a receipt is signed, and with which key,** is an open question below.

### The kernel's licence

- **libkrunfw is linked dynamically, never statically,** and every binary distribution of ampoule that includes it also ships the source of its Linux kernel and of the library. Its licences (checked 2026-12-05, release 6.0.0): the bundled kernel and its patches are GPL-2.0-only, the library code LGPL-2.1-only, and a program that links it need not take either licence.

### Memory

- **One VM per task.** A long task asks the guest to drop its caches before it ends. Free page reporting in libkrun's `REPLACE` mode returns part of the freed memory to macOS.
- **The caller charges a VM's memory to the model's budget,** as the glossary defines it.

### Engines

- **On macOS, an engine runs under the App Sandbox,** in a helper of ampoule's own. The helper is signed ad hoc, with the entitlements the engine needs: `network.server` for a TCP port, and a read-only exception for an interpreter's install where one is needed. The exception is fixed when the helper is signed.
- **The helpers come from a pool of bundle identifiers.** A slot is emptied and reused for the next run, and the pool never holds more containers than it has slots.
- **The model is cloned into the helper's container.** Llama.cpp and MLX are the engines. Ollama is not an engine of the project: it was dropped on 2026-12-04 (the project's runtime list, chrysopoet principles 0006), so no engine needs the network client entitlement.
- **Engines do not run in a microVM,** because the GPU does not reach one ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)).
- **On Linux and Windows, an engine runs in that system's native sandbox,** with the same policy as on macOS: the model folder read-only, its cache, the GPU devices, one local socket, and no network. The mechanism of each system is decided in its own ADR. ADR 0002 lists the candidates: Landlock with namespaces and seccomp on Linux, and AppContainer with a job object on Windows.

### Why both commands and engines are confined

Both sandboxes stay. Commands are the first piece to build, and the engine sandbox is the second.

**For the command sandbox**
- An agent runs the commands the model proposes, and a prompt injection can make any of them hostile. Running code that the model chose is the core risk of an agent, so it has to be confined.
- A command reads the workspace and writes to it, so what it can reach is what a mistake or an attack can damage. The changeset and the network relay bound that.

**For the engine sandbox**
- **Model files come from outside.** A GGUF file is parsed by native code in the engine, before any policy applies. A crafted file could take over the engine process, and that process has the user's rights unless it is confined.
- **Chat templates run.** A GGUF file carries a Jinja chat template, which the engine renders. MLX can run code from a Hugging Face model when `trust_remote_code` is set. A model is data from a third party, and the engine executes parts of it.
- **Prompts carry attacker-controlled content.** Web pages, tool output and file contents reach the engine as prompts. Engine bugs triggered by such input are less likely than command injection, but the input is not trusted.
- **The engine's API is open.** llama-server listens on localhost with no key and, as its own log warns, allows every CORS origin. A web page in the user's browser can send it requests. A command sandbox does not cover this path, because the engine is not a command.
- **Confining an engine is small and fixed.** It reads one model and its own cache, and it serves one socket. The policy is simple to write and to test, and the measurements in [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md) show no speed cost: llama.cpp and MLX both ran at host speed under the App Sandbox.
- **The Security principle** (the general principles, section 2) says each component gets the least access it needs. An engine that runs with the user's whole rights breaks that rule, and dropping its confinement would need an explicit, recorded decision.

**Against it, and why the cost is accepted**
- It adds signed helpers, a fixed pool of containers, a read-only exception list for MLX's Python, and a signing step for distribution.
- It is built second, so commands are not held back by it.

### Why engines are not in the microVM

- **The GPU exists only on the host.** On macOS a guest runs on Hypervisor.framework, and the Apple GPU is shared with the host, so a guest cannot own it. On Linux a GPU can be passed through only with a second card, which the host then loses.
- **So every GPU path has a host process that drives the GPU and parses what the guest sends.** Whatever crosses into the guest, Vulkan commands for Venus, CUDA calls for remoting, or ggml graphs for llama.cpp's RPC backend, that host process parses it and needs its own native confinement on each system.
- **The engine sandbox therefore confines the native piece that touches the GPU,** and the microVM would add a second process and a protocol without removing that piece. Engines stay in the App Sandbox on macOS and in a native sandbox on Linux and Windows, under one policy and one contract test suite.
- **Commands are the exception:** they use no GPU, so one microVM with the same guest serves every system.

### Windows and Linux

- **Commands on Windows run in the same libkrun microVM,** on the Windows Hypervisor Platform, with the same adapter, guest image and agent as on macOS and Linux. libkrun's Windows backend is on its main branch and in no release yet (checked 2026-12-05; the latest release is 1.19.8). ampoule takes it from the first release that has it, never from a development revision, so all three systems use one released libkrun.
- **Until then, and on Windows on ARM,** a request to run a command in the sandbox on Windows is refused with a typed error, and the command never runs unconfined ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)). libkrun's Windows backend is for x86-64 only.
- **The user turns on the Windows Hypervisor Platform once,** which needs an administrator and a restart. Windows Home has it. Without it, a start is refused with a typed error that names the missing feature.
- **Windows behaviour is not verified.** As for the rest of ampoule on Windows, the code is built and linted in a container, and its tests are not run ([ADR 0001](0001-ampoule-product.md)).
- **Engines on Windows** run in a native Windows sandbox, chosen in its own ADR.
- **Engines on Linux** run in a native Linux sandbox, chosen in its own ADR.

## Consequences

**Positive**
- One VMM, one guest image and one agent on macOS, Linux and Windows, so one behaviour to test.
- Every command's writes are a changeset that can be reviewed or undone before they touch the workspace.
- A secret never enters the guest, and a denied request gets a typed answer that a program can read.
- A receipt records what a run was allowed to do, what it did on the network, and what changed.
- The App Sandbox runs llama.cpp and MLX at host speed, with the GPU.

**Negative**
- Every run pays the cost of starting a VM, and its memory comes back only when it ends.
- libkrun has no snapshot API, so a fork is a new run, not a restore.
- The App Sandbox containers cannot be removed, so the pool's size is fixed by design.
- The relay is plain HTTP in the spike. HTTPS needs its own decision.
- Windows has no commands until a release of libkrun has its Windows backend, and none on ARM. A workspace on NTFS is copied, not cloned. Windows engines wait for the Windows ADR.

## Alternatives considered

- **Virtualization.framework as a second backend on macOS.** Rejected for now. It ran commands faster and built slightly faster, but it boots more slowly, holds all of a restored guest's memory, and runs only on macOS, so the design would have two behaviours. Its figures are in ADR 0002, and the measurement can be repeated if libkrun's behaviour on macOS changes.
- **microsandbox as the dependency.** Rejected. Its lifecycle is much slower, it is a beta of a large code base, and it keeps its data outside the project's data directory. Its relay and secret design is the model for ours.
- **A warm pool of booted VMs.** Rejected. An idle VM holds its memory, and a boot is fast enough for a command session.
- **Restoring a snapshot for each command.** Rejected for now. A restore is no faster than a boot and holds the full memory of the guest.
- **Engines in a microVM.** Rejected, because the GPU does not reach a microVM.
- **Venus, in a guest that runs the engine.** Rejected for now. In smolvm's guest the engine did not start within a 20-minute run (spike 4 in ADR 0002). Even if it worked, virglrenderer and MoltenVK run on the host and parse guest commands, so they would need native confinement too.
- **CUDA remoting (smolvm's, or similar).** Rejected for an OS-independent design. It needs an NVIDIA GPU, and its own documents say it is not a hardened boundary.
- **llama.cpp's RPC backend, with the engine's parsers in the guest and a GPU worker on the host.** Not measured. The worker still needs native confinement on every system, and it adds a protocol and a second process. Rejected: it does not remove the native piece, and llama.cpp's own documents say its RPC server is "insecure". It could be revisited for llama.cpp alone if the worker became a narrow product with its own tests.
- **A relay on a network device with firewall rules.** Rejected. The property we need is that the guest has no network device at all.

## Open questions

- **HTTPS.** Whether and how the relay inspects TLS to substitute a placeholder. Its own ADR, with the checks named above.
- **Receipts.** The signing key: where it is kept, and how a receipt is verified.
- **When libkrun releases its Windows backend.** Not released as of 2026-12-05 (latest release 1.19.8, 2026-11-06), and no release date is published. Upstream runs its unit and integration tests on Windows runners (libkrun PRs 1008 and 1052, merged 2026-11-19 and 2026-12-02). Whether ampoule's contract tests pass on a real Windows machine is not checked: none is available to the project, and Docker here runs Linux only. Until it runs there, Windows behaviour is not verified. The check is postponed to a later ADR. The likely way to run it is over SSH to a Windows x86-64 machine with Windows Hypervisor Platform on, which the owner would provide.
- **Linux engine sandbox.** The mechanism (Landlock with namespaces and seccomp, or another) is decided in its own ADR. The engine is not in a microVM.
- **Windows engine sandbox.** The mechanism (AppContainer with a job object, or another) is decided in its own ADR.
- **Change time on Windows: partly checked.** libkrun's Windows virtio-fs is the only path that changes a file's times on the host, through `SetFileInformationByHandle`. It sets the access and write times and sends `ChangeTime: 0`, which Windows reads as "leave unchanged" (`src/devices/src/virtio/fs/windows/passthrough.rs`, libkrun main at 7244f04). So a guest's time change does not write NTFS's change time. Whether NTFS moves its own change time when a write time is set through a handle is not checked: it needs a Windows machine. Until it is, a changeset on Windows may miss a change whose times were put back. This check is postponed with the Windows backend, to the same Windows machine reached over SSH.
- **ampoule's own licence: decided, `MIT OR Apache-2.0`** (owner, 2026-12-05). No crate declares it yet, and no product in chrysopoet does. Recording it for all products is an organisation decision, and no manifest carries it until that is recorded. Dynamic linking of libkrunfw is compatible with it, as above.
- **Distribution: postponed to a later ADR.** On macOS, an ad hoc signed binary with a quarantine attribute is killed when run (exit 137), and `spctl` rejects it, with or without the hypervisor entitlement. Removing the attribute lets it run. This was checked with a simulated download, not a real one. A downloaded build needs a Developer ID signature and notarisation, or an install path that sets no quarantine. Neither is tested: this Mac has no signing identity.
- **The spikes' code** becomes product code in ampoule, with tests, in the pieces this decision names.

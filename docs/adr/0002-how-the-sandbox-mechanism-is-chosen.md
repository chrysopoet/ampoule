---
number: 0002
title: "How the sandbox mechanism is chosen: what any mechanism must meet, the options so far, and how the choice is made"
type: deferred
status: Approved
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

### A candidate: ampoule builds the program's world, and its writes come back as changes

Found and tried on 2026-12-04. It is a candidate, not a choice: more options come before the choice.

The options in the table below confine a program by telling the system what to forbid, in each system's own terms. This candidate turns that round: ampoule builds the world the program runs in from what the policy grants, and nothing else is in it.

- **Only what is granted exists.** ampoule puts each granted folder into the program's world as a copy-on-write clone (on APFS one `clonefile` call, which copies no data). A path the policy does not name is not hidden from the program: it is not there. Deny by default follows from how the world is built, not from a list of rules.
- **Writes are a transaction.** The program writes to the clone, never to the original. When it ends, ampoule gives the caller the changes: the files added, changed and deleted. The caller applies them, discards them, or reads them first. A run can be undone, reviewed before it touches anything, and run several times from the same start to keep the best result.
- **Changes are found by change time.** A file of the clone whose change time (ctime) is after the clone was taken is added or changed; a file of the original that the clone lacks is deleted. A program can set a file's modification time, but not its change time, so it cannot hide a change.
- **The network is a relay or nothing.** The world has no network device. A policy that grants hosts gets a relay in ampoule, reached over a local channel, that lets only those hosts through and records each connection. The relay can add a credential to a request on its way out, so a secret never enters the world. Not built or measured yet.
- **Two kinds of world behind one interface:**
  - *Commands* run in a Linux microVM (libkrun was tried). The granted folders are shared into it with virtio-fs, the system and the toolchain come from a pinned disk image cloned for each run, and it has no network device.
  - *Engines* on macOS, which need the GPU, run under a helper with the App Sandbox. ampoule makes the helpers itself: it writes a bundle with a bundle identifier of its own and signs it ad hoc, so each run at the same time has a container of its own. The engine's files are cloned next to the helper, and the model and the engine's private folder into the container. The engine serves on a Unix socket in the container and has no network entitlement.
- **A helper proves it is confined before it runs anything.** A helper signed wrongly runs unconfined with no error, as an experiment showed. So the helper first tries a path that must be denied, and refuses to start the program if it can open it.

#### What the experiments measured

On an Apple M5 Pro with 24 GB and macOS 27.2.1, recorded with ledgerbook in the workspace `ampoule`, and read back with `ledgerbook summary --measurement NAME --observation wall_time` (or the observation named). Medians, with the range, of the runs recorded after warm-up.

| Question | Measurement | Result |
|---|---|---|
| Start a microVM, run `/bin/true` in it, and stop it (30 runs) | `sandbox-start` | 123 ms (110–131). `docker run` in a Docker Desktop that already runs: 115 ms (104–131), within the noise. The host, through `sh`: 19 ms |
| One more command in a running microVM (1,000 in one loop, 10 runs) | `sandbox-exec` | 1.0 ms each, against 0.76 ms on the host |
| The memory of the microVM's process (`peak_memory`) | `sandbox-start`, `sandbox-build` | 109 MiB for `/bin/true`. About 1.9 GiB after a build, which it keeps |
| A clean debug build of ampoule, 228 crates, 8 jobs (5 runs, `build_time`) | `sandbox-build` | The host, for macOS: 2.9 s. Docker Desktop with a bind mount: 5.9 s. A microVM with its root on a cloned disk image and the target on that disk: 4.8 s. A microVM with everything over virtio-fs: 8.4 s |
| Clone a tree, find the changes of an edit (5 changed, 2 added, 1 deleted), and discard the clone (10 runs, `clone_time`, `diff_time`, `discard_time`) | `sandbox-cow` | 8,193 files: 67 ms, 156 ms, 0.45 s. 25,879 files: 205 ms, 455 ms, 1.4 s. 114,138 files: 0.93 s, 1.27 s, 5.0 s. The changes were exact in every run |
| An engine under the App Sandbox helper against the same engine on the host: llama-server, a 24B model of 9.4 GB, an 800-token prompt and 64 tokens out (5 runs, `http_total`, `service_ready`) | `sandbox-engine` | The request: 5.26 s against 5.17 s. Ready: 1.05 s against 0.95 s. Both within the noise. The GPU ran at full speed with no grant for Metal's caches: the system gives each bundle identifier a cache folder of its own |
| Start a helper with a new bundle identifier, and one that exists (15 runs) | `sandbox-appsandbox-start` | New: 637 ms (575–1193), most of it the system creating the container. Existing: 35 ms (25–56) |
| Clone the 9.4 GB model and the engine's folder into a container | timed once, not recorded | 31 ms |

Checked, not measured:

- **The microVM** with no network device refuses a TCP connection to an outside address. A change made inside it, including one whose modification time was set back to 2020, shows in the changes.
- **Under the App Sandbox helper,** the program and every process it starts (`sh`, `cat`, `curl`, a program with no signature of its own) cannot read the home folder, `/tmp`, `/opt/homebrew` or `/Users/Shared`, cannot write outside the container, and cannot connect out, with or without the entitlement to serve on the network. One run's helper cannot read another run's container.

#### What a design has to handle

- **libkrun turns the network on by default.** Its implicit vsock device passes the guest's sockets to the host: a connection to an outside address succeeded until that device was turned off. The adapter always turns it off, and a contract test checks it.
- **libkrun passes the command line through the kernel's,** which breaks an argument with a space in it. Commands need a small agent in the guest, reached over vsock, which also runs each further command in a running microVM.
- **A microVM keeps the memory it touched.** On a Mac that memory is taken from the model. Free page reporting, or a balloon, is to be tried.
- **The toolchain belongs on a disk image, not on virtio-fs:** 4.8 s against 8.4 s for the same build.
- **The App Sandbox runs programs only from the helper's own folder.** A program in the container or in `/tmp` cannot be run, so an engine's binaries are cloned next to the helper. The system's folders, such as `/Applications`, stay readable, and `/Volumes` can be listed.
- **A container cannot be removed.** Its contents can, but the system's container manager protects the folder and its metadata, so a helper made for each run would leave an empty container behind for good. Helpers are therefore taken from a small pool of bundle identifiers, one for each run at the same time, and a container is emptied between runs.
- **A helper signed wrongly runs unconfined, silently.** A bundle without `CFBundleExecutable` got no entitlements. Hence the self-check.
- **Ad hoc signing is enough** on the machine that signs, for the App Sandbox and for the hypervisor entitlement. No Developer ID is needed. It does not hold for a downloaded package: a quarantined ad hoc signed binary is killed when run, so a download needs a Developer ID and notarisation, or an install path that sets no quarantine ([ADR 0004](0004-the-sandbox-mechanism.md), checked 2026-12-05).

#### The measurements for the decision

Taken on 2026-12-04, after the options above were read, on the same Mac, with the organisation's sandboxlab tool. Recorded with ledgerbook in the workspace `ampoule`, condition `tool=sandboxlab`; read back with `ledgerbook summary --measurement NAME --observation OBS --condition tool=sandboxlab`. Medians of every recorded run that passed.

The guests of the two microVM stacks are set up as follows. Both run Alpine 3.22 from a pinned Docker image, with a static agent (`vagent`) as the first process, started by `/sbin/vinit`. The Virtualization framework runs Kata Containers 4.4.0's guest kernel (`vmlinux`, 6.18), downloaded and checked against its SHA-256 by `setup`. libkrun runs the same userland on its own kernel, bundled in libkrunfw.

Three ways to run a Linux microVM for commands. libkrun and the Virtualization framework run the same agent in the guest, reached over vsock; microsandbox 0.8.4 is driven through its command, `msb`, from its own Homebrew tap. The guest has 512 MiB and no network unless said.

| Question (measurement, observation) | libkrun | Virtualization framework | microsandbox |
|---|---|---|---|
| Boot until the agent answers (`sandbox-command`, `agent_ready`) | **104 ms** | 171 ms | 1,703 ms |
| Start, run `true`, stop, through sandboxlab; the host through it takes 44 ms (`sandbox-start`, `wall_time`) | **140 ms** | 243 ms | 1,874 ms |
| One more command in a running microVM (`sandbox-command`, `per_command`) | 0.93 ms, through libkrun's Unix socket for vsock | **0.22 ms** | 22.8 ms, one `msb exec` each |
| 8 microVMs at once, until all answer (`sandbox-density`, `all_ready`) | **210 ms** | 365 ms | 10,660 ms |
| Resident memory of each idle microVM, 1 to 8 at once (`sandbox-density`, `resident_per_vm`) | 106 MiB | **100 MiB** | 115 MiB |
| Clean build of ampoule, 8 jobs, target on the guest's root disk (`sandbox-build`, `build_time`) | 4.89 s | **4.63 s** | 6.54 s |
| Memory kept 30 s after that build, guest caches dropped, 4 GiB guest (`sandbox-memory`, `vm_footprint_kept`) | 1,888 MiB; **1,269 MiB** with free page reporting set to `REPLACE` | 1,430 MiB, its peak | not measured |
| Restored from a saved state, until the agent answers, against a boot (`sandbox-restore`, `agent_ready`) | not possible | 160 ms against 173 ms | 1,484 ms against 1,718 ms |
| The restored microVM's memory, against a booted one | not possible | 584 MiB against 69 MiB of footprint: all its memory | **69 MiB** against 122 MiB resident: copy-on-write |

For reference, the same build takes 2.72 s on the host for macOS and 5.81 s in Docker Desktop.

The three runtimes as engines under the App Sandbox helper, against the same engine on the host, the model loaded with each run (`sandbox-engine`, `sandbox-engine-ollama`, `sandbox-engine-mlx`, `http_total`):

| Runtime | Host | Helper | What the helper needs beyond the App Sandbox |
|---|---|---|---|
| llama.cpp (llama-server, 24B model) | 5.17 s | 5.26 s, within the noise | `network.server`, or nothing when it serves on a Unix socket |
| Ollama 0.40 (Qwen3 4B) | 1.027 s | 1.026 s, within the noise | `network.client` too: Ollama's server reaches its own runner over TCP on localhost, which the App Sandbox counts as connecting out, and which then lets it reach the internet |
| MLX, mlx-lm 0.32 (Qwen3 4B, 4 bit) | 0.987 s | 0.987 s, within the noise | A read-only exception, fixed at signing, for the Python install and the folders of the five libraries its modules load (OpenSSL, mpdecimal, SQLite, xz, zstd), found from the modules with `otool` |

What else the measurements found:

- **Restored guests repeat their random numbers unless the generator is reseeded.** Three restores of one state gave the same bytes from `/dev/urandom`, even after the agent added fresh entropy: Linux 6.18 does not reseed its generator when entropy is added. The agent also forces a reseed (`RNDRESEEDCRNG`), and then each restore differs, at a cost of 0.5 ms. sandboxlab's `probe` checks it.
- **A restore is not faster than a boot.** The Virtualization framework restores in about the time it boots and holds all the guest's memory; microsandbox shares the memory but takes 1.5 s. Saving a world is worth it for the state it keeps, such as a warm toolchain, not for speed.
- **Memory comes back only when the microVM ends.** With `REPLACE`, libkrun gives back part of what a guest frees, slowly, and only after the guest drops its caches; the Virtualization framework gives back nothing without a balloon the host drives. So a microVM serves one task and is thrown away, and a long session asks the guest to drop its caches.
- **microsandbox's own layer costs about 1.5 s** on every create and restore, against 0.1 s for libkrun called directly, and its command adds about 20 ms to each command. It answers a request the policy denies with its own HTTP reply, `{"code":"network_policy_denied", ...}`, which a program inside can read. It refuses to fork a sandbox whose network goes through its host side without an explicit authorization. Its binary carries the entitlement that turns off library validation.

#### Spikes 1 to 4, and the measurements behind the choice

Taken on the same Mac, with the organisation's sandboxlab tool, recorded in the ledgerbook workspace `ampoule` under the condition `tool=sandboxlab`. Each figure is the median of the recorded runs.

**Spike 1: a task in the world** (`sandbox-task`, 5 runs each after 1 warm-up, cold target directory each run). A clone of the workspace, an agent's edit (a line appended to a file, and a new file), `cargo test --workspace --offline`, the changeset, and the discard. For libkrun the edit and the test run inside the VM. The changeset was exactly the two changes in every run.

| Phase | Host | libkrun |
|---|---|---|
| Clone (`clone_time`) | 20 ms | 23 ms |
| Edit, build and test (`run_time`; for libkrun it includes the boot) | 41.9 s | 31.6 s |
| Changeset (`diff_time`) | 15 ms | 25 ms |
| Discard (`discard_time`) | 16 ms | 22 ms |
| Total (`total_time`) | 41.9 s | 31.7 s |

In this measurement the microVM was not slower than the host; the host was slower on the cold build. The cause is not established.

**Spike 2: the relay** (`sandbox-relay`, 5 sessions, each 50 requests to an allowed host and one to a host that is not allowed). The guest reached a stand-in upstream on the host through the relay. The stand-in answers 200 and says only whether the authorization it received is the real one.

| Observation | Median (range) |
|---|---|
| Round trip seen by the guest (`guest_ms`) | 0.47 ms (0.45–0.47) |
| Time in the relay (`relay_ms`) | 0.33 ms (0.32–0.34) |
| Time of the upstream exchange (`upstream_ms`) | 0.31 ms (0.31–0.32) |
| The relay's own cost (`relay_overhead_ms`) | 0.012 ms (0.012–0.013) |

- Each of the 50 allowed requests had its placeholder replaced, and the upstream accepted every one. The request to the other host was refused with 403, and the upstream was not reached by it.
- **Nothing of the real value reached the guest.** Read from the host, the VM process's memory and the VM's disk image held 0 occurrences of the real value in every run. A positive control found the placeholder in the VM's memory (7 to 9 occurrences), so the scan does read the guest.

**Spike 3: the App Sandbox pool** (`sandbox-pool`, 100 sequential cycles and 100 rounds of four cycles at once, four bundle identifiers). A cycle empties its container, copies in 200 files (3.2 MB), runs `cat | wc -c` under the sandbox, and checks the count.

| Observation | Median (range) |
|---|---|
| One cycle, sequential (`run_time`) | 132 ms (116–169) |
| One round of four at once (`run_time`) | 262 ms (241–311) |
| Containers in the pool (`containers`) | 4 after every one of the 200 runs |

The runs used the four containers of the pool, and the count of containers with that prefix stayed at four. Containers left by earlier experiments remain and cannot be removed by hand.

The spike code is in `tools/sandboxlab/spikes/`. It is experimental and is not product code.

**Spike 4: an engine in a microVM** (`sandbox-gpu`, 3 runs each, llama.cpp at one commit, `llama-bench -p 512 -n 128 -r 2`, Qwen3-4B Q4_K_M). The host runs its own Metal build; the guest runs the same source with Vulkan, on a Linux 6.12 kernel, 4 vCPU and 8 GiB.

| Way | Prompt, 512 tokens (`pp512_tps`) | Generation, 128 tokens (`tg128_tps`) |
|---|---|---|
| Host, Metal | 2,020 tokens/s | 91.9 tokens/s |
| Guest, no GPU (`-ngl 0`) | 92 tokens/s | 37.0 tokens/s |
| Guest, Venus (Vulkan over virtio-gpu) | not measured | not measured |

- **The guest without a GPU is far slower:** 22 times slower on prompts and 2.5 times on generation. The guest has 4 vCPU against the host's 15 cores, so part of the gap is cores, not the VM. The gap is still too large for an engine that serves a session.
- **Venus did not reach the GPU, because the host offered no renderer.** The guest sees the virtio-gpu device with blob resources, host-visible memory and context init, and the Vulkan loader finds the Venus driver. A probe of the guest kernel's driver shows that the host offers no capability set at all (`VIRTGPU_PARAM_SUPPORTED_CAPSET_IDs` is 0), so Venus has nothing to talk to. The libkrun of Homebrew's core repository is built without a 3D renderer. The krunkit stack (the `slp/krun` tap) builds libkrun with `GPU=1` against a fork of virglrenderer with Venus on MoltenVK.
- **With that stack it still did not work.** With the tap's libkrun 1.19.8, linked to virglrenderer-krun 0.10.4e, and krunkit's own settings (`VENUS | NO_VIRGL`, and a GPU window as large as the host's memory), the host announces 5 capability sets, but the guest's driver times out waiting for the first one (`timed out waiting for cap set 0`), and libkrun logs no activity of its GPU worker and no error. The cause is not found, and the time set for this investigation is spent. The venus cell's failed runs are recorded as "not passed" and do not count. The sandbox checks of sandboxlab's probe still pass on the tap's build. The measurements of [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md) and of spikes 1 to 3 were taken with Homebrew's core build of the same version.
- **The two builds of libkrun 1.19.8.** Homebrew's core formula `libkrun` links MoltenVK but no virglrenderer, so its virtio-gpu device offers no renderer. The tap's formula `slp/krun/libkrun` is the same version, built with `make GPU=1` against `slp/krun/virglrenderer-krun` 0.10.4e (virglrenderer with `-Dvenus=true` on MoltenVK). It replaces the core formula when installed, because both are named `libkrun`. It was installed only for this spike, and the core build is installed again. Every other measurement in this ADR was taken with the core build, and sandboxlab's probe passes on both.
- **In smolvm's guest, Venus reaches the GPU, but llama.cpp does not get to work.** smolvm 1.38.3 bundles its own libkrun, virglrenderer and MoltenVK. Its guest reports `Virtio-GPU Venus (Apple M5 Pro)` to `vulkaninfo`, and llama.cpp finds it (`uma: 1`, `fp16: 1`, `int dot: 0`, `matrix cores: none`, so its fast paths are off). The same `llama-bench` with Vulkan did not finish starting in 21 minutes, not even an 8-token prompt with 4 tokens out, while the VM process used one core the whole time. Whether it was compiling pipelines through MoltenVK or had hung is not known, and the run was stopped at the time set for it. No throughput is recorded. An engine that cannot start in 20 minutes cannot serve.
- **Consequence for this decision:** a single microVM for engines is not shown to be viable, and on macOS it could not run MLX on the GPU anyway, because MLX has only a Metal backend. It needs the GPU path, and that path is not working yet. The App Sandbox on macOS remains the measured way to run engines at host speed.

#### Against what any mechanism must meet

| Need | Commands, in a microVM | Engines, under the App Sandbox helper |
|---|---|---|
| Deny by default | Yes: only what is cloned or shared exists | For the user's data. The system's folders stay readable |
| A denial is a typed error | A refused start, yes. A path the program looks for is simply missing; knowing each denied access needs ampoule to serve the files itself, which was not tried | A refused start, yes. A denied access is the system's, and ampoule does not see it |
| The policy is ampoule's own type | Yes | Yes |
| Wraps the supervisor | Yes: the supervisor starts the microVM's process | Yes: the supervisor starts the helper |
| Same behaviour on every system | The guest is the same Linux on macOS and Linux, and on Windows once libkrun releases its Windows backend | macOS only. Engines on Linux and Windows need their own mechanism |
| No deprecated interface, no vendor grant | Yes | Yes |
| Library first | libkrun and its kernel are libraries | A helper binary ships with ampoule, which writes and signs the bundles around it |

#### Not answered yet

- **Windows engines.** Windows commands use libkrun's Windows backend ([ADR 0004](0004-the-sandbox-mechanism.md)).
- **Engines on Linux,** and whether a microVM can give an engine the GPU at a cost worth paying.
- **The relay:** not built, so not measured. The agent in the guest is built in sandboxlab and measured above.
- **Knowing each denied access** in a microVM: ampoule would serve the shared folders itself.
- **A command that needs macOS programs,** such as `xcodebuild`: a Linux microVM cannot run it; the App Sandbox helper might.
- **The licence of libkrunfw,** which ships a Linux kernel, when ampoule links it.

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
| **App Sandbox,** in a signed helper that starts the program | macOS | Yes, with helpers that ampoule makes and signs itself, and the granted files cloned into the container (checked) | Yes, at full speed (measured) | Yes: every process it starts stays confined (checked) | Ad hoc signing on the machine; no Developer ID (checked) | Part of the candidate above, for engines |
| **Endpoint Security** | macOS | Yes | Yes | Yes | An entitlement Apple must grant, root, a system extension | Not reachable for a user who installs ampoule |
| **Landlock, with a network namespace or seccomp** | Linux | Yes | Yes | Yes | A kernel with Landlock ABI 4 or later; user namespaces for the network namespace | A candidate for Linux; whether it works in the Linux container of the cross-system check is not known |
| **A Linux virtual machine per task** (Apple's Virtualization framework or Containerization on macOS, KVM on Linux, the Host Compute Service under WSL2 on Windows), with only granted folders shared and no network device | All three | Yes | No | No: Linux programs only | Apple silicon and a recent macOS; a kernel and a disk image that the project builds, pins and ships | One mechanism for commands everywhere; engines stay outside it |
| **[libkrun](https://github.com/libkrun/libkrun),** a virtual machine library with its kernel shipped as a library | macOS, Linux; Windows (x86-64, on the Windows Hypervisor Platform) on its main branch, in no release yet (checked 2026-12-05; latest release 1.19.8) | Yes | Through Vulkan, at a cost not measured | No: Linux programs only | The hypervisor entitlement on macOS, given by ad hoc signing (checked); the kernel's licence | A way to build the option above for three systems with one adapter, once its Windows backend is released. On Windows that backend has virtio-fs and vsock, and needs the Windows Hypervisor Platform turned on once by an administrator. Part of the candidate above, for commands. Its network is on by default |
| **Firecracker** | Linux | Yes | No | No | `/dev/kvm` | No shared folders (no virtio-fs), so a workspace cannot be shared |
| **A macOS virtual machine** | macOS | Yes | Limited, speed not known | Only what is installed inside | A macOS image | At most two at once under the licence; heavy |
| **WebAssembly (WASI)** | All three | Yes | No | No: WebAssembly programs only | A runtime | Cannot run `cargo`, `git` or `python3`. **Rejected** for commands |
| **Restricted token, AppContainer and a job object** | Windows | Yes, with access lists on each granted path | Not checked | Yes | Nothing | A candidate for Windows |
| **Windows Sandbox** | Windows | Partly | Not checked | Only what is installed inside | Windows Pro or Enterprise | Heavy |
| **[drumsd](https://github.com/drums-labs/drumsd)** (read at e7d5078, 2026-11-29): a daemon that runs many Linux desktops on one host, each in its own namespaces (a user namespace with a host uid range of its own, pid, mount, network, ipc, uts), a cgroup, an overlay root, no capabilities beyond a set, `no_new_privs`, a seccomp blocklist and loopback only; each is restored or forked from a CRIU checkpoint held in memory, not booted | Linux (Ubuntu 24.04 on x86_64) only | Yes, as task files | No | Only what its desktop image holds | Root: a daemon that owns cgroups and namespaces, a uid delegation in `/etc/subuid`, an installer run with `sudo`; a CRIU fork under GPL-2.0, run as its own program | Not a library but a daemon with an HTTP API, a seccomp blocklist rather than an allowlist, and by its own account a user namespace is not a microVM. Not a candidate. Worth taking: forking a running world from a checkpoint, a gate after each start that proves the isolation held, and a uid range of its own for each world on Linux (open questions) |
| **[Jasmine](https://github.com/arjunkshah12345-hash/jasmine-sandbox)** (read at 6dcc60d, 2026-12-02): a daemon that runs each sandbox as a Firecracker microVM, made by restoring a memory snapshot of a booted template onto a reflink clone of its disk; a static agent is the guest's first process, reached over vsock; a running sandbox can be paused, snapshotted (only its written pages, merged onto a clone of the base) and resumed or restored several times | Linux with KVM only; macOS only through a Linux VM with nested KVM, for development | Yes, by its API | No (planned) | No: Linux programs only | Root, KVM, a daemon under systemd; XFS with reflink for its disks | Its own figures, on a CI runner with nested virtualisation: 87 ms from create to the first command, 4.1 ms for a command. Files go in and out through its API, as Firecracker shares no folders, and every sandbox has a network out through NAT, with the metadata address and the host blocked, so it is not deny by default. Not a candidate: Linux only, root, a daemon. Worth taking: a world made by restoring a snapshot rather than booting, the guest agent as its first process, and new clock and entropy given to the guest after every restore (open questions) |
| **[microsandbox](https://github.com/superradcompany/microsandbox)** (read at 12007db, 2026-12-04, version 0.8.4, beta): a library and a command that run each sandbox as a libkrun microVM, in a process of its own, as the user who starts it, with no daemon. It uses its own fork of libkrun and of its kernel. The guest sees an OCI image under a writable layer of its own, and only the host folders mounted into it, served over virtio-fs by a broker on the host that keeps paths inside the shared root and enforces read-only on the host side. All traffic goes through a network stack in the host process (smoltcp), with rules per host and port. A secret enters the guest as a placeholder, which that stack replaces with the real value on its way to an allowed host, after intercepting TLS and checking the DNS answer, the SNI and the `Host` header. Full snapshots save a running VM's memory, CPUs and devices, and are restored several times with copy-on-write memory, locally only | macOS (Apple silicon), Linux (KVM), Windows 11 (the Windows Hypervisor Platform, preview) | Yes | No | No: Linux programs only | The hypervisor entitlement on macOS, `/dev/kvm` on Linux, WHP on Windows; no root | **A candidate for commands, not measured.** It is built the way the candidate above is, and adds what that does not have yet: a network relay with secrets kept on the host, forking a running world, and Windows. Against it: about 327,000 lines of Rust, beta with breaking changes announced, libkrun taken from a git revision of its fork, a catalog of its own in `~/.microsandbox`, and by default the guest may reach the public internet, so ampoule would have to deny it on every start. Neither its documents nor its guest agent were seen to give the guest new entropy after a restore |
| **A dedicated user for each run on macOS,** with access lists on the granted folders, `pf` rules that block the network, and resource limits | macOS | Yes | Yes | Yes | Root, to create the users and to load `pf` rules | Shares the kernel, and every other user's readable file stays readable to it. Rejected: it needs root, which the App Sandbox helper of the candidate above does not, for the same speed |
| **[krunai](https://github.com/slp/krunai)** (read at 818a4ea, 2026-11-18, version 0.2.5), from libkrun's author: a command that runs AI agents in libkrun microVMs. It downloads a Linux base image, keeps one disk per VM, and offers create, start, stop, clone, export and import. The project folder is shared at `~/work`, and the agent is reached over SSH | macOS; Linux announced | Not as a policy: the project folder is always shared | No: it sets no GPU device | No: Linux programs only | libkrun, gvproxy for the network, qemu-img, an SSH client | Not a candidate. It gives every VM full network access through gvproxy, has no policy of grants, keeps VMs that live on across runs, and is a command, not a library. Close to the candidate above in its use of libkrun; its network and lifecycle are the opposite of the candidate's |
| **[smolvm](https://github.com/smol-machines/smolvm)** (read from its README and its `docs/gpu.md`, 2026-12-04), and its GPU over vsock (a post of 2026-07-14): a command and libraries for Node, Python, Rust and Go that run microVMs on libkrun in the caller's process, with no daemon. Networking is off by default; egress can be limited to named hosts, and a credential can be given as a placeholder. For the GPU it offers Venus over virtio-gpu, with virglrenderer and MoltenVK bundled on macOS, and, separately, CUDA remoting: shims in the guest send CUDA calls over vsock to one host process that holds the GPU and serves every VM | macOS (Apple silicon), Linux, Windows (WHP, no GPU) | Yes, egress to named hosts | Venus on macOS and Linux, by its documents, which show `Virtio-GPU Venus (Apple M1 Pro)` from a guest; CUDA only on NVIDIA hosts | No: Linux programs only | libkrun; for CUDA, an NVIDIA GPU and driver on the host | **Measured, version 1.38.3, from its own Homebrew tap; not a candidate.** Through its command, a VM starts, runs `true` and stops in 731 ms, against 140 ms for libkrun called directly, and each further command takes 34.4 ms (`sandbox-start`, `sandbox-command`). Its Venus path works on this Mac: a guest reports `Virtio-GPU Venus (Apple M5 Pro)`. But llama.cpp with Vulkan in that guest did not finish starting in 21 minutes, even for an 8-token prompt, with the VM process on one core the whole time (spike 4 below). Its CUDA remoting does not apply on macOS, and its documents say that it "shouldn't be treated as a hardened multi-tenant boundary": the host process parses every guest's calls and holds one GPU context for all VMs |
| **A pool of virtual machines started ahead, with copy-on-write disks** | All three | Yes | No | No | As for a virtual machine per task, and the memory of each idle machine | An optimisation of a virtual machine per task, adopted only if measurements show a cold start is too slow. On a Mac, idle machines take memory from the model |

## Open questions

- **Which options to add to the list** before the choice. Open to anyone; the owner decides when the list is complete. Named, not yet looked at: Apple's Containerization (a virtual machine for each container, on the Virtualization framework), Docker Sandboxes (a microVM of its own on all three systems), Brig, Microsoft MXC and nono (sandboxes made of each system's own mechanisms), and vibebox (a Linux virtual machine for each project, on the Virtualization framework, which says it re-enters a running one in under 5 s and gives each 2 GB by default).
- **Whether engines are confined on macOS with the App Sandbox helper** of the candidate above, which runs all three runtimes at their speed, and whether Ollama, which then reaches the network, is confined that way or run only through llama.cpp. Decided by the owner.
- **Windows engines.** Their mechanism, and whether one exists that meets the needs above. Windows commands are decided in [ADR 0004](0004-the-sandbox-mechanism.md).
- **Whether commands use libkrun directly, the Virtualization framework, or microsandbox.** Measured above. Decided by the owner.
- **Forking a running world, not only its files.** A world saved while it runs (a microVM's memory and devices, as drumsd does with CRIU for containers) and restored several times would start a command with a warm toolchain, and run several attempts from one point. Jasmine does it with Firecracker's snapshots: a world is made by restoring a booted template, in 87 ms by its own figures, and a snapshot of a running world keeps only its written pages. Every restore of one snapshot starts with the same clock and the same state of the guest's random number generator, so the agent in the guest must be given a new time and new entropy before anything runs, as Jasmine's is. libkrun 1.19.8 has no function to save or restore one (its header has none); microsandbox's fork of libkrun has, and restores with copy-on-write memory. The Virtualization framework saves and restores a Linux microVM; the costs of both are measured above, and neither is faster than a boot.
- **Proving the isolation after each start.** The helper's self-check of the candidate above is one such proof. A set of them, run after every start and returned with the run (no network device, no host path, the uid map), so that a world whose proof fails is never used, as drumsd's gates do.
- **A uid range of its own for each world on Linux,** so a process that escapes one cannot own another's files, if Linux confines commands with namespaces rather than a microVM.
- **The network for commands that need it,** such as fetching dependencies: a proxy on the host that the policy grants, or none.

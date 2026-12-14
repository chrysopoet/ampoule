# ADR nbn5: The belljar tier: an adapter of the machine port, its world one image of the root and the grants

## Context

ampoule's runner port is `Machine` and `Guest` in `ampoule-sandbox` ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): `boot` makes a guest of a `World` (a root folder, grants, disks, an overlay, a relay, host ports, memory and processors), and the guest answers `check`, runs many commands with `exec`, runs one on a `terminal`, and gives its memory at `stop`. The microVM's adapter, `ampoule-krun`, does it with an agent in the guest ([ADR 494k](2026-12-08-145326-494k-the-vm-runner-its-errors-memory-and-workspace-walk.md)).

belljar, another product, runs a Linux program in a process VM with no guest kernel. Read at its commit `693a9b1` on 2026-12-14, its port is `Platform::run(&World) -> Outcome`:

- **One program for each run,** given as its bytes with its arguments. Its environment is empty and its working folder is the root.
- **Its files are one carboy image,** mapped read-only, and its writes go to a carboy layer file made new for the run. A run cannot start from an earlier layer, and a world has one image.
- **Its output is descriptors 1 and 2 together,** given when the run ends.
- **No network, no terminal, no other crossing,** and no ceiling on memory or processors.
- **A `Cancel` ends a run from outside;** a cancelled run leaves no layer file.
- **One VM for each process,** which needs the hypervisor entitlement. It runs on macOS on Apple silicon; elsewhere the platform is `NoPlatform`.

carboy's `Source` port builds an image from any tree, and `LayerView::changes` reads a layer's changes against its image. potion keeps a pack as a carboy image. The project's ADR db9u puts belljar behind the runner port as a tier, in a new crate `ampoule-belljar`, with the microVM kept beside it.

## Decision

### Where the tier sits

- **`ampoule-belljar` is an adapter of `Machine`.** Each `Guest::exec` is one belljar run. `boot_checked`, the sessions, the workspaces and the receipt of the VM sandbox stay as they are, the machine contract applies to it as to the microVM, and a tier is replaced by changing one adapter.
- **A runner process for each guest,** `ampoule-belljar-runner`, signed with the hypervisor entitlement (`hypervisor.entitlements` beside the crate). Only one VM fits in a process, and a product that uses ampoule then needs no entitlement, as [ADR 494k](2026-12-08-145326-494k-the-vm-runner-its-errors-memory-and-workspace-walk.md) decided for the microVM's runner. It is started through sequester, so `stop` gives the runner's peak memory as `Usage`.
- **The runner's command line starts with `--protocol N`,** as the microVM's does. Its exit codes: 2 for a command line it refuses (`runner_refused`), 5 with its own number for another protocol (`runner_mismatch`), and 3 when the system has no belljar platform (`sandbox_unsupported`).
- **The library asks with the wire's requests** (`Ping`, `Check`, `Run`) over the guest's Unix socket, and the runner gives one answer for each in a frame of its own; for a run, the exit, both streams, and whether they were cut at `OUTPUT_LIMIT`.
- **The runner maps each run's layer file** to read its changes, checked in full first, since its bytes come from the guest's side. So `ampoule-belljar` is one of the platform adapters that may hold `unsafe` code, in that one module ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)).

### The world's image

- **The root folder and each grant's folder are packed into one carboy image** at `boot`: the grant's folder at its guest path, over what the root has there, and any folder on the way made. The image is kept in the guest's own scratch folder and deleted with it.
- **`check` is answered by the runner:** its build, `ampoule-belljar <version>`, and each grant it packed as a mount with its access. It reports no network interface, since belljar gives a world no device. A runner of another build fails the start checks, as a stale agent does on the microVM.
- **A pack is a read-only grant of potion's tree,** packed into the image with the rest. A world's disks (erofs images) are refused.

### A command

- **The program is found in the image** by the command's `PATH`, or `/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`, as the microVM's agent starts with. A program not there is `NotStarted(NotFound)`, a file without an execute bit `NotStarted(NotAllowed)`, and a working folder not there `NotStarted(NotFound)`.
- **It runs through the image's `/bin/sh`,** which sets the command's environment (with `HOME=/root` and the `PATH` above unless the command sets them), changes to its folder, sends standard error to a file in the run's layer, and replaces itself with the program. So the program's standard output is belljar's output, and its standard error comes back apart from it.
- **The output reaches the command's sink when the run ends,** standard output first.
- **A time limit or an interruption cancels the run.** The run then leaves no layer, so nothing it wrote reaches a folder, and no output comes back.
- **A run that belljar fails for another reason,** such as a program it cannot load, is `guest_lost` with belljar's words.

### Writes

- **Each run's changes are written to the folders they belong to** when it ends, in the order the layer gives them: under a read-write grant into the grant's folder, and elsewhere into the root folder, which is the caller's clone, as the microVM writes its root. A change under a read-only grant, or to a grant's own folder, is dropped.
- **The next run sees them:** the image is packed again before a run when the one before it changed anything.

### What the tier refuses

- **`tier_unsupported`, a code of the core,** with what the tier cannot give as data (`TierFeature`): the relay (`network`), host ports, disks, an overlay, a trust certificate, a terminal, a system call belljar does not answer (with its number), and an image with no `/bin/sh`. A world is refused before the runner starts, and a terminal before anything runs.
- **Not refused, and not enforced:** the world's memory and processors. belljar has no ceiling for either, so the tier records neither.

### The machine contract

Twelve of the fifteen cases of `ampoule-testkit`'s `machine_contract` run for the tier, by `run_all_except`, which runs every case of the contract's table except those named. The three it names, each with its own check:

| Case | Why it does not apply | What the tier does instead |
|---|---|---|
| `a_read_only_grant_cannot_be_written` | belljar has one layer over the whole image, so a write under a read-only grant succeeds in the run | The write never reaches the grant's folder |
| `output_reaches_the_sink_before_the_command_ends` | belljar gives the output when the run ends | The sink gets it all at the end |
| `a_command_on_a_terminal_gets_its_input_and_its_size` | belljar has no terminal | `tier_unsupported` with `terminal` |

### Against the microVM

ampoule's benchmarks run for both tiers through the machine port, with ledgerbook (`examples/tiers.rs`, `examples/tiers.toml`): a guest's start, the read of 100,000 files of 64 bytes from a read-only grant, and a cold `cargo build` of a project in a root of potion's packs, each from the boot to the stop, with the runner's peak footprint.

- **The belljar tier is the faster and the smaller** on the start (at least 40 % sooner, a peak at least 50 % lower), the read (at least 50 % sooner with its boot, a peak at least 50 % lower) and the build's run (at least 25 % sooner, a peak at least 30 % lower).
- **The gap is its boot of a large root,** which it packs first: the microVM boots the build root sooner, and the build's whole guest life, boot included, is within the noise of the microVM's. The packing is in proportion to the root's bytes, so a root of a few megabytes, as the guest image, boots sooner on belljar.

### Systems

- **On a system without a belljar platform** the runner exits 3 before it opens its socket, and `boot` is `sandbox_unsupported`. Windows has no Unix socket in the library, so there `boot` says so without starting the runner.
- **The tests that need the hypervisor and ampoule's guest image are opt-in,** in the local 5-minute group, as the microVM's are: `AMPOULE_TEST_IMAGE=PATH/rootfs cargo test -p ampoule-belljar -- --ignored`.

## Consequences

**Positive**

- A command runs with no guest kernel and no file server, through the same port, start checks and session as on the microVM.
- The tier's writes are carboy's changes, read from the layer's index, not from a file server.
- What belljar cannot give is named by one code and a value, never a silent difference.

**Negative**

- Packing costs time at `boot`, and again before a run that follows one that wrote, in proportion to the bytes of the root and the grants: for a root of a toolchain, its boot is slower than the microVM's.
- A session's writes are written to the host folders after every run, and the root is a folder the caller clones, as for the microVM.
- Inside a run, a read-only grant is writable; only the host is protected.
- Standard error and standard output are not ordered against each other, and neither is seen while the program runs.
- A change that a program of the host makes to the root or a grant's folder while a guest runs is seen by its commands only after a run of the guest writes, when the image is packed again. The microVM's shares are live.
- A world asks for memory and processors that the tier does not limit.
- The build of ampoule needs belljar's: the sentry's target (`aarch64-unknown-none-softfloat`) and `ld.lld` on macOS.
- No command or session of ampoule chooses the tier yet: the VM sandbox's composition boots the microVM.
- Not verified: Linux and Windows, where only the refusal is built and tested.

## Alternatives considered

- **A tier beside the VM sandbox, at the sandbox's level,** with a run of its own. It would repeat the composition of the policy, the workspace, the start checks and the receipt for a second run type. Rejected for an adapter of the port.
- **belljar in the caller's process.** No runner to start, but the product that uses ampoule would need the hypervisor entitlement, and only one session could run in a process. Rejected, as for the microVM in ADR 494k.
- **The runner as an agent of the wire's protocol,** streaming `Output` and ending with `Exited`. belljar streams nothing, and a belljar failure, such as a system call it does not answer, has no response in the agent's protocol. Rejected for answers of the runner's own.
- **`check` answered by the library from the world it was given.** It would check nothing: a runner of another build, or one that packed other grants, would pass. Rejected for the runner's answer.
- **The command's environment and folder through `env` alone.** busybox's `env` cannot change the folder, and standard error would stay mixed with the output. Rejected for the shell.
- **A layer folded into the next image** (an image of the old image and its layer) **instead of the writes reaching the folders.** The root and the read-write grants would differ from what the command wrote until the session ends, unlike the microVM, and it packs the same bytes. Rejected.
- **The packs as disks, as for the microVM.** belljar reads no erofs image. Rejected for potion's trees in the world's image.

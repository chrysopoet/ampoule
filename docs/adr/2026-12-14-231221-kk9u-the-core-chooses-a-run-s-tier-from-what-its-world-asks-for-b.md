# ADR kk9u: The core chooses a run's tier from what its world asks for: belljar when it lacks nothing, or the tier a request names

## Context

ampoule has two tiers of its machine port: the microVM, a Linux guest with its own kernel ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), and the belljar tier, a process VM with no guest kernel ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). Until now every session of the VM sandbox booted the microVM, and the belljar tier was reached only through its machine. The project's ADR db9u asks that a session choose the belljar tier, with both tiers kept.

The belljar tier gives no overlay, and sets no ceiling on memory or processors. Its relay, host ports and sockets are links of belljar's boundary port, and the relay's certificate goes into its world's trust bundle, as on the microVM (ADR nbn5). A session of the core always opens a relay, a kept copy is a layer under an overlay, and a pack or a read-only grant of many small files reached the guest as a disk, which the tier refused. Measured through the machine port, the belljar tier starts a guest sooner and holds a smaller peak footprint than the microVM, and reads many files sooner (ADR nbn5).

## Decision

### Who chooses

- **The core chooses, before anything is copied or started.** `choose_tier(request, kept, belljar)` in `ampoule-sandbox` gives the tier of a session, and `Sandbox::open` and `open_kept` call it first, so every caller gets one answer and a refusal leaves nothing behind.
- **A request names its tier,** `Request::tier`: `TierChoice::Auto`, the default, or `TierChoice::Only(tier)`.
- **`Auto` takes the belljar tier when the sandbox has it and the world asks for nothing it lacks,** and the microVM otherwise. `belljar_lacks(request, kept)` names the first such need, a layer (`Request::layer`, or a kept copy opened), and gives the feature `tier_unsupported` carries for it. A command on a terminal (`Request::terminal`) runs on the belljar tier, on its runner's pseudo-terminal (ADR nbn5).
- **The belljar tier named with a need it lacks is `tier_unsupported`** with that feature; named when the sandbox does not have it, `sandbox_unavailable`. The microVM named is always taken.
- **Memory and processors are not needs.** Every policy states them; they size a microVM, and the belljar tier sets no ceiling of either.

### A session on the belljar tier

- **The sandbox has the tier when its caller gives its ports** (`Sandbox::with_belljar`, `BelljarPorts`): its machine, a cloner whose copy has no layer, and the build its guests report to the start checks.
- **The relay is opened and the ports linked on either tier,** so a refused host is a decision in the receipt wherever a command runs.
- **The project is a copy of its own,** from the tier's cloner, since the tier mounts no layer.
- **Every grant is a share.** The tier packs a grant's folder into its world's image itself, so a disk written first would only be read again.
- **A pack reaches the tier as its carboy image.** A pack is kept on the machine as a carboy image with an EROFS sidecar ([ADR m8p3](2026-12-14-202442-m8p3-read-only-disks-are-carboy-images-with-an-erofs-sidecar.md)). The world carries it as a disk, and the runner maps the image and packs its contents into the world's image at its guest path, read from the image with no folder written out; it reports it to `check` as a read-only mount, never reads the sidecar, and drops a write under it, as under a read-only grant. The runner takes it as `--disk IMAGE GUEST`, so the tier no longer refuses disks.
- **The receipt names the tier** through its start checks' build: `ampoule-belljar <version>` or the microVM's agent.

### The composition and the command

- **The runner is `ampoule-belljar-runner` beside `ampoule`,** found as the microVM's runner is (`belljar_runner_beside`) and signed with its crate's `hypervisor.entitlements`. `Vm::here` finds it; the composition offers the tier to the core's choice only on a system with a belljar platform (macOS on Apple silicon) and while the file is there, and its copies go in the workspace's copies folder. The tier named on another system is `sandbox_unsupported`; named with no runner, `sandbox_unavailable`, naming the file.
- **A caller tells the composition what the request cannot show:** `Prepared::choose_tier`, `use_terminal` (`vm shell`), and `keep_copy` (`vm session --keep`). `place_layer_in` asks for a layer too.
- **The command takes `--tier auto|microvm|belljar` on `vm run` and `vm session`,** else `AMPOULE_TIER`, else `auto`. A value that is not one is `usage`.

### What the choice gives

Measured with ledgerbook (`crates/ampoule-vm/examples/tier-choice.toml`, measurement `ampoule-tier-choice`): `ampoule vm run` of a policy with no host, as a user runs it, the core's choice (`auto`, which took belljar) against the microVM named, for a command that does nothing and for a read of 2,000 files of 4 KiB from the project. Each run is the whole command, from the policy read to the receipt.

- **A run ends sooner on the core's choice:** at least 25 % for a command that does nothing (claim c10) and at least 15 % for the read (claim c12).
- **Its world holds less:** a peak footprint at least 60 % lower for a command that does nothing (claim c11) and at least 45 % lower for the read (claim c13).

### The microVM

- **The microVM stays in the product as the fallback and the comparison baseline, not as a tier chosen by default.** Until belljar closes the gaps of [ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md) (its item `belljar-tier-needs`), `Auto` still takes the microVM for a world that needs what the belljar tier lacks. The measurement `ampoule-tier-choice` keeps the microVM named as the baseline of each claim above.
- **It is removed when all of these hold:** every gap is closed in belljar; `ampoule-tier-choice` shows the belljar tier at or above each bound on every world the microVM ran, with its spread; no tier boots the guest image. Then the guest image and its runner are deleted in one change.
- **Its adapter stays in the product, behind the machine port** ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), so the comparison can run it. The core takes it only for a world the belljar tier cannot give, and a comparison names it.

## Consequences

**Positive**

- A run that needs no layer, on a terminal or not, with a network, ports and sockets or without, runs with no guest kernel, sooner and smaller, with nothing to set.
- One rule decides the tier for every caller, and its answer is data: a feature, never a silent difference.
- A pack's kept image serves both tiers; no tree of it is written out.
- The microVM, its image and libkrun stay, for every world the belljar tier cannot give.

**Negative**

- A world on the belljar tier has no memory or processor ceiling, though its policy states one; it waits for belljar (gap (8) of ADR nbn5).
- A run on the belljar tier copies the project, where the microVM reads it through a layer, and packs it, its grants and its packs into one image at the start, in proportion to their bytes: a large project or a large pack boots slower than on the microVM. A pack is shared between worlds only once belljar maps an image over a base.
- Inside a run on the belljar tier a read-only grant or a pack is writable; only the host is protected (ADR nbn5).
- A runner beside `ampoule` that is not signed fails every run the core gives the tier, until it is signed or removed.
- The command links the belljar tier and belljar's crates: what `ampoule` ships grows by five crates, from 143 to 148 (`cargo tree -p ampoule-cli -e normal`).
- A caller that needs the microVM for a reason the request cannot show (a command that uses a system call belljar does not answer, a toolchain with many threads) names it.
- Not verified: Linux and Windows, where belljar has no platform; there the composition offers only the microVM.

## Alternatives considered

- **No relay on the belljar tier, and a host sent to the microVM.** It was the choice until belljar carried a connection through its boundary port. Rejected now that it does: a world with a host would boot a guest kernel for nothing.
- **Drop the microVM now.** A world that needs a layer would fail until belljar closes that gap. Rejected; its removal waits for the criteria above.
- **The caller chooses, with the microVM as the default.** Nothing would change for a user who does not know the tiers, and every caller would repeat the rule of what the tier lacks. Rejected for the core's choice with a name to override it.
- **The tier in the policy file.** A policy says what a world may reach, not what runs it, and the same policy runs on either tier. Not taken; a flag and an environment variable name it for one run.
- **The choice from the workload as well,** taking the microVM where the belljar tier is slower, such as a large root. A request does not show its workload, and the start and the read are faster on the belljar tier, with its peak lower on every workload measured. Rejected for the world's needs alone, with the microVM named where a caller knows better.
- **The memory and processors of a policy as needs.** Every policy states them, so the belljar tier would never be chosen. Rejected.
- **A pack as a read-only grant of potion's tree.** potion's tree is not kept on the machine; the pack is kept as its carboy image. Rejected for the image read in place.
- **A grant's disk written for the belljar tier too.** The runner packs a grant's folder itself, so the disk would be read again to pack it. Rejected for a share.
- **The overlay of a layer composed by the runner,** so a kept copy could run on the belljar tier. It would read overlayfs's whiteouts and attributes in a second place. Not taken: a kept copy stays on the microVM.

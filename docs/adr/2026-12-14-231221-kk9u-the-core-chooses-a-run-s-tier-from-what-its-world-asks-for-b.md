# ADR kk9u: The core chooses a run's tier from what its world asks for: belljar when it lacks nothing, or the tier a request names

## Context

ampoule has two tiers of its machine port: the microVM, a Linux guest with its own kernel ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), and the belljar tier, a process VM with no guest kernel ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). Until now every session of the VM sandbox booted the microVM, and the belljar tier was reached only through its machine. The project's ADR db9u asks that a session choose the belljar tier, with both tiers kept.

The belljar tier shows a layer's overlay, the caller's folder under the layer's upper folder, and writes a run's changes into the upper folder in overlayfs's form; it holds a world to its memory and tells it its processors, without holding its threads to that many. Its relay, host ports and sockets are links of belljar's boundary port, and the relay's certificate goes into its world's trust bundle, as on the microVM (ADR nbn5). A session of the core always opens a relay, a kept copy is a layer under an overlay, and a pack or a read-only grant of many small files reached the guest as a disk, which the tier refused. Measured through the machine port, the belljar tier starts a guest sooner and holds a smaller peak footprint than the microVM, and reads many files sooner (ADR nbn5).

## Decision

### Who chooses

- **The core chooses, before anything is copied or started.** `choose_tier(request, belljar)` in `ampoule-sandbox` gives the tier of a session, and `Sandbox::open` and `open_kept` call it first, so every caller gets one answer and a refusal leaves nothing behind.
- **A request names its tier,** `Request::tier`: `TierChoice::Auto`, the default, or `TierChoice::Only(tier)`.
- **`Auto` takes the belljar tier when the sandbox has it,** and the microVM otherwise, whatever the world asks for: a layer, a kept copy, a terminal, a host, ports and sockets, memory and processors all run on the belljar tier (ADR nbn5).
- **The belljar tier named when the sandbox does not have it is `sandbox_unavailable`.** The microVM named is always taken.
- **What the belljar tier cannot answer is known only when a command runs:** a system call belljar does not answer, or a command kept with more than one thread, is `tier_unsupported` with its feature then, and a caller that knows it names the microVM.

### A session on the belljar tier

- **The sandbox has the tier when its caller gives its ports** (`Sandbox::with_belljar`, `BelljarPorts`): its machine and the build its guests report to the start checks.
- **The relay is opened and the ports linked on either tier,** so a refused host is a decision in the receipt wherever a command runs.
- **The project is the sandbox's workspace, on either tier.** Both tiers use the sandbox's cloner, so the VM sandbox's layer serves both: the caller's folder read-only under the layer's upper folder. The belljar tier shows it as one overlay of its world's image and writes a run's changes into the upper folder in overlayfs's form, which the layer workspace reads as it reads the microVM's (ADR nbn5). The form is one crate, `ampoule-upper`, which both read and the belljar tier writes.
- **Every grant is a share.** The tier packs a grant's folder into its world's image itself, so a disk written first would only be read again.
- **The world's root is potion's userland pack, read in place** (claims c19, c20). Where the belljar tier may be taken (the request names no microVM, and the composition offers the tier), `Vm::prepare` makes the userland pack ready, kept or built by the install world and locked in ampoule's own `root.lock` in the packs' folder, and the request carries it as `Request::root_image`. The core then gives the world an empty root folder over it, not a clone of the guest image: the runner (`--root-image IMAGE`, protocol 8) reads the pack's image as carboy's shared image 0, the root folder takes the world's changes outside its grants in overlayfs's form, and the receipt names the pack's image. The guest image is needed only when the microVM is taken, and fetched then. A root pack that cannot be made, as with no network, leaves the guest image the root, and the command says so. The userland holds a shell, coreutils, git, a C compiler, and every command potion's plans run (`wget`, `tar`, `gzip`, `awk`, `sed`, `cmp`, `find`).
- **A pack is checked against its stamp, and read again only once its files change** (claim c22): after a passing check its files' size, inode and change time are recorded beside it, so the userland's 662 MB are not hashed at every run.
- **A pack reaches the tier as its carboy image.** A pack is kept on the machine as a carboy image with an EROFS sidecar ([ADR m8p3](2026-12-14-202442-m8p3-read-only-disks-are-carboy-images-with-an-erofs-sidecar.md)). The world carries it as a disk, and the runner maps the image and places it at its guest path as one of carboy's shared images, so its bytes stay in the pack's image and no folder is written out; it reports it to `check` as a read-only mount, never reads the sidecar, and the world refuses a write under it, as under a read-only grant. The runner takes it as `--disk IMAGE GUEST`, so the tier no longer refuses disks.
- **The receipt names the tier** through its start checks' build: `ampoule-belljar <version>` or the microVM's agent.

### The composition and the command

- **The runner is `ampoule-belljar-runner` beside `ampoule`,** found as the microVM's runner is (`belljar_runner_beside`) and signed with its crate's `hypervisor.entitlements`. `Vm::here` finds it; the composition offers the tier to the core's choice only on a system with a belljar platform (macOS on Apple silicon) and while the file is there, and its copies go in the workspace's copies folder. The tier named on another system is `sandbox_unsupported`; named with no runner, `sandbox_unavailable`, naming the file.
- **A caller tells the composition what the request cannot show:** `Prepared::choose_tier`, `use_terminal` (`vm shell`), and `keep_copy` (`vm session --keep`). `place_layer_in` asks for a layer too. None of them changes the tier.
- **The command takes `--tier auto|microvm|belljar` on `vm run`, `vm session` and `vm shell`,** else `AMPOULE_TIER`, else `auto`. A value that is not one is `usage`.
- **potion's install world roots in the userland, with no guest image** (`Vm::with_install_root`, claims c27, c28). It takes the core's choice, and on the belljar tier its world roots in the userland pack this machine keeps. With none kept, as on a fresh machine, it roots in potion's bootstrap root: the userland's pinned packages, each fetched with ampoule's download adapter and checked against its pin, unpacked on the host into a carboy image. The userland's own first install runs there, and so does any pack's install made before the userland is kept. The bootstrap root is written once for the sandbox, in the system's temporary folder, and removed with it, never kept: a machine needs it once, until the userland pack is kept. A bootstrap that cannot be written, as with no network, is `sandbox_unavailable`, with potion's code (`bootstrap_fetch_failed`, `bootstrap_mismatch`, ...) as its cause. An install world's sandbox never builds a pack, so an install never starts another. Every pack installs on the belljar tier, whose world's layer holds 4 GiB of data (claim c17); a program that makes a system call the tier does not answer fails as the install's own error, with no second run on the microVM. Where the belljar tier is not offered, the install world runs on the microVM and its guest image.
- **The microVM's runner is needed only when the core takes the microVM;** with the belljar tier, a missing one stops nothing (claim c18).

### What the choice gives

Measured with ledgerbook (`crates/ampoule-vm/examples/tier-choice.toml`, measurement `ampoule-tier-choice-userland`): `ampoule vm run` of a policy with no host, as a user runs it, the core's choice (`auto`, which took belljar) against the microVM named, for a command that does nothing, a read of 2,000 files of 4 KiB from the project, and a write of as many into it, through the layer every run's copy is. The belljar tier's world roots in the userland pack. Each run is the whole command, from the policy read to the receipt.

- **A run ends sooner on the core's choice:** at least 25 % for a command that does nothing (claim c10) and at least 15 % for the read (claim c12).
- **Its world holds less:** a peak footprint at least 60 % lower for a command that does nothing (claim c11), and at least 40 % lower for the read (claim c13) and 35 % for the write (claim c25).
- **A write of many files ends sooner:** at least 50 % for the write of 2,000 files (claim c21).
- **A kept copy's world gains as much:** `ampoule vm session --kept` of the same read (`tier-choice-kept.toml`, measurement `ampoule-tier-choice-userland-kept`) ends at least 50 % sooner (claim c23) with a process tree's peak footprint at least 35 % lower (claim c24).
- **Each program the world starts costs more on the userland root than on the guest image's.** The read's bound was 45 % on the guest image's root and is 40 % on the userland's. The read starts two programs of the userland's GNU coreutils, which loads five libraries more than the guest image's busybox (`libselinux`, `libpcre2`, `libcrypto`, `libacl`, `libattr`), and belljar gives the writable pages of each library its own block of memory. Measured on the belljar tier alone, guest image root against userland root (ledgerbook `ampoule-userland-root-read`): a command that starts no program holds the same, one `cat` holds 6 MiB more of world memory, and the read 17 MiB more, about 5 MB of the process's footprint. A smaller block where a library's pages lie is belljar's to give; the root stays the userland pack, so that a world has no guest image.

### The microVM

- **The microVM stays in the product as the fallback and the comparison baseline, not as a tier chosen by default.** `Auto` takes it only where the sandbox has no belljar tier: a system without a belljar platform, or no runner beside the binary. The measurement `ampoule-tier-choice-userland` keeps the microVM named as the baseline of each claim above. Named, it boots the guest image alone and makes no userland pack (claim c26).
- **It is removed when all of these hold:** every gap is closed in belljar; `ampoule-tier-choice-userland` shows the belljar tier at or above each bound on every world the microVM ran, with its spread; no tier boots the guest image, the install world's included. Then the guest image and its runner are deleted in one change.
- **Its adapter stays in the product, behind the machine port** ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), so the comparison can run it, and a comparison names it.

## Consequences

**Positive**

- Every run, with a layer or a kept copy, on a terminal or not, with a network, ports and sockets or without, runs with no guest kernel, sooner and smaller, with nothing to set.
- One rule decides the tier for every caller, and what the belljar tier cannot answer is data: a feature, never a silent difference.
- The project is not copied on either tier, and a layer kept on one tier opens on the other.
- A pack's kept image serves both tiers; no tree of it is written out.
- The microVM, its image and libkrun stay, for a system without a belljar platform and as the baseline.

**Negative**

- A run on the belljar tier packs the project under its layer, its grants and its packs into one image at the start, in proportion to their bytes, where the microVM reads them through shares: a large project or a large pack boots slower than on the microVM. A pack is not shared between worlds: carboy's refresh keeps a base only for the same paths, and a pack lies at its guest path, so sharing it needs carboy to place a base image at a path.
- A runner beside `ampoule` that is not signed fails every run the core gives the tier, until it is signed or removed.
- The command links the belljar tier and belljar's crates: what `ampoule` ships grows by five crates, from 143 to 148 (`cargo tree -p ampoule-cli -e normal`).
- A command that uses a system call belljar does not answer fails with `tier_unsupported` on the core's choice; a caller that knows it names the microVM.
- Not verified: Linux and Windows, where belljar has no platform; there the composition offers only the microVM.

## Alternatives considered

- **The guest image's clone as the belljar tier's root.** The solution until the userland pack could be read in place: every run cloned the image and checked its digest twice, and the tier needed the guest image on the machine. Rejected for the pack's image, shared, which no run copies.
- **The userland pack locked beside the policy.** The policy names the toolchains its project asks for; the root is ampoule's. Rejected for ampoule's own lock in the packs' folder.
- **The install world rooted in the guest image** (`Vm::with_image_root`), with a plan the belljar tier could not run sent to the microVM: the solution while potion's plans ran busybox's tools, which the userland lacked, and `apk` called `mount`, which belljar did not answer. Every install needed the guest image. Rejected once potion's userland holds every command its plans run and belljar answers `mount`.
- **The bootstrap root kept in the packs' folder,** with a stamp checked at each use. It serves only until the userland pack is kept, so a kept copy would be stale data to check and remove. Rejected for one written per sandbox and removed with it; a failed first install fetches the packages again.

- **No relay on the belljar tier, and a host sent to the microVM.** It was the choice until belljar carried a connection through its boundary port. Rejected now that it does: a world with a host would boot a guest kernel for nothing.
- **Drop the microVM now.** A world that makes a system call belljar does not answer would have no tier to run on, and the comparison no baseline. Rejected; its removal waits for the criteria above.
- **The caller chooses, with the microVM as the default.** Nothing would change for a user who does not know the tiers, and every caller would repeat the rule of what the tier lacks. Rejected for the core's choice with a name to override it.
- **The tier in the policy file.** A policy says what a world may reach, not what runs it, and the same policy runs on either tier. Not taken; a flag and an environment variable name it for one run.
- **The choice from the workload as well,** taking the microVM where the belljar tier is slower, such as a large root. A request does not show its workload, and the start and the read are faster on the belljar tier, with its peak lower on every workload measured. Rejected for the world's needs alone, with the microVM named where a caller knows better.
- **The memory and processors of a policy as needs.** Every policy states them, so the belljar tier would never be chosen. Rejected.
- **A pack as a read-only grant of potion's tree.** potion's tree is not kept on the machine; the pack is kept as its carboy image. Rejected for the image read in place.
- **A grant's disk written for the belljar tier too.** The runner packs a grant's folder itself, so the disk would be read again to pack it. Rejected for a share.
- **The microVM for a world with a layer or a kept copy** (`belljar_lacks`), with a copy of the project from a cloner of the belljar tier's own: the solution while the tier showed no overlay. A kept copy could not run on the belljar tier, and every other run copied the project. Rejected once the runner composes the overlay, with the form in one crate that both the layer workspace and the runner use, so overlayfs's marks are read in one place.
- **A layer workspace of carboy's own for the belljar tier,** its changes kept as a carboy layer. A copy kept on one tier would not open on the other, and the layer workspace would need a second reading. Rejected for overlayfs's form, which both tiers write.

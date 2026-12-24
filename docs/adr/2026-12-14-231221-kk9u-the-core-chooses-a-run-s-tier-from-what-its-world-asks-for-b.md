# ADR chrysopoet/ampoule/kk9u: The VM sandbox runs every world on belljar, over potion's userland pack, and the microVM is removed

## Context

ampoule's VM sandbox had two tiers of its machine port: the microVM, a Linux guest with its own kernel booted from ampoule's guest image ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), and the belljar tier, a process VM with no guest kernel ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). The project's ADR db9u asks that a world run with no guest image. The core chose the belljar tier whenever the sandbox had it and kept the microVM as the fallback and the comparison baseline, to be removed once every gap of the belljar tier was closed in belljar, the belljar tier met each bound below on every world the microVM ran, and no tier booted the guest image.

All three now hold. belljar answers every system call the workloads make, a FIFO and a socket node, `mount`, a terminal's name, a layer of 4 GiB, an image over a base and shared images. Every world, the install world's included, roots in potion's userland pack, which holds a shell, coreutils, git, a C compiler and every command potion's plans run. The measurements below meet their bounds.

## Decision

### One machine

- **The VM sandbox has one machine, belljar's** (`ampoule-belljar`). The microVM's machine and runner (`ampoule-krun`), its guest agent (`ampoule-agent`), the guest image (`image/`, `ampoule-image`, the image's fetch and archive) and ampoule's libkrun build (`libkrun/`) are deleted (claim c29).
- **No tier is chosen.** `TierChoice`, `choose_tier`, `BelljarPorts`, `Request::tier`, and the command's `--tier` and `AMPOULE_TIER` are gone: with one machine there is nothing to name, and one way to run a world.
- **A system without a belljar platform has no VM sandbox:** `Vm::prepare` refuses it with `sandbox_unsupported` before anything is made (its test runs on such a system, in the Linux container of the project's cross-system check), and a missing runner with `sandbox_unavailable`, naming the file (claim c18). Today that is every system but macOS on Apple silicon; belljar's KVM and Windows platforms are one adapter of the machine port each, later. The native sandbox is unchanged.
- **What belljar cannot answer is known only when a command runs:** a system call it does not answer, or a command kept with more than one thread, is `tier_unsupported` with its feature then.

### A world

- **The relay is opened and the ports linked for every world** (claims c1, c14), so a refused host is a decision in the receipt.
- **The project is the sandbox's workspace.** A layer is shown as one overlay of the world's image, and a run's changes go into its upper folder in overlayfs's form, which the layer workspace reads (claim c16). The form is one crate, `ampoule-upper`.
- **Every grant is a share.** The runner packs a grant's folder into its world's image itself.
- **The world's root is potion's userland pack, read in place** (claims c19, c20). `Vm::prepare` makes the userland pack ready, kept or built by the install world and locked in ampoule's own `root.lock` in the packs' folder, and the request carries it as `Request::root_image`. The core gives the world an empty root folder over it: the runner (`--root-image IMAGE`, protocol 8) reads the pack's image as carboy's shared image 0, the root folder takes the world's changes outside its grants in overlayfs's form, and the receipt names the pack's image. A policy names no image.
- **A pack is checked against its stamp, and read again only once its files change** (claim c22): after a passing check its files' size, inode and change time are recorded beside it, so the userland is not hashed at every run.
- **A toolchain pack is its carboy image, placed at its guest path as a shared image** ([ADR m8p3](2026-12-14-202442-m8p3-read-only-disks-are-carboy-images-with-an-erofs-sidecar.md); claims c5, c6). Its bytes stay in the pack's image, no folder is written out, it is reported to `check` as a read-only mount, and the world refuses a write under it.
- **The receipt's start checks name the runner's build,** `ampoule-belljar <version>`.

### The composition

- **The runner is `ampoule-belljar-runner` beside `ampoule`** (`belljar_runner_beside`, claim c9), signed with its crate's `hypervisor.entitlements`. `Vm::here` finds it.
- **A caller tells the composition what the request cannot show:** `use_terminal` (`vm shell`), `keep_copy` (`vm session --keep`) and `place_layer_in`.
- **potion's install world roots in the userland, with no guest image** (`Vm::with_install_root`, claims c27, c28). Its world roots in the userland pack this machine keeps; with none kept, as on a fresh machine, in potion's bootstrap root: the userland's pinned packages, each fetched with ampoule's download adapter and checked against its pin, unpacked on the host into a carboy image. The bootstrap root is written once for the sandbox, in the system's temporary folder, and removed with it, never kept. A bootstrap that cannot be written is `sandbox_unavailable`, with potion's code as its cause. An install world's sandbox never builds a pack, so an install never starts another. Every pack installs there, in a layer that holds 4 GiB of data (claim c17).

### What the removal rests on

Measured with ledgerbook before the removal (measurements `ampoule-tier-choice-userland` and `ampoule-tier-choice-userland-kept`; the specs went with the microVM): `ampoule vm run` of a policy with no host, as a user runs it, the belljar tier over the userland pack against the microVM over the guest image, for a command that does nothing, a read of 2,000 files of 4 KiB from the project, a write of as many into it, and the read on a kept copy. Each run is the whole command, from the policy read to the receipt.

- **A run ended sooner on belljar:** at least 25 % for a command that does nothing (claim c10), 15 % for the read (claim c12), 50 % for the write (claim c21) and 50 % for the kept copy's read (claim c23).
- **Its world held less:** a peak footprint at least 60 % lower for a command that does nothing (claim c11), 40 % for the read (claim c13), 35 % for the write (claim c25) and 35 % for the kept copy's process tree (claim c24).
- **The read's bound is 40 %, not the 45 % measured on the guest image's root.** The read starts two programs of the userland's GNU coreutils, which loads five libraries more than the guest image's busybox (`libselinux`, `libpcre2`, `libcrypto`, `libacl`, `libattr`), and belljar gives the writable pages of each library its own block of memory: on belljar alone (ledgerbook `ampoule-userland-root-read`) one `cat` holds 6 MiB more of world memory, and the read about 5 MB more of the process's footprint. A smaller block is belljar's to give.

## Consequences

**Positive**

- Every run, with a layer or a kept copy, on a terminal or not, with a network, ports and sockets or without, runs with no guest kernel and no guest image, with nothing to set.
- One machine: no rule of choice, no second adapter, no libkrun build, and no image to build, pin, upload or fetch. What `ampoule` ships falls from 149 to 145 packages (`cargo tree -p ampoule-cli -e normal`).
- A pack's kept image serves every world as a shared image; no tree of it is written out.

**Negative**

- Linux and Windows have no VM sandbox until belljar's KVM and Windows platforms, where the microVM had a Linux path (built, never verified). The native sandbox is their sandbox meanwhile.
- A command that makes a system call belljar does not answer fails with `tier_unsupported`, with no other machine to run it on.
- A world packs the project under its layer and its grants into its image at the start, in proportion to their bytes.
- A runner beside `ampoule` that is not signed fails every VM run until it is signed.
- The measured comparison has no baseline left to run again; its results stay as the evidence of the removal.
- Not verified: Linux and Windows.

## Alternatives considered

- **The microVM kept as the fallback and the comparison baseline,** taken where the sandbox had no belljar tier, with `--tier auto|microvm|belljar` and the core's choice: the solution until the criteria above held. It kept a second machine, libkrun, a guest agent and a guest image to build and pin, for systems where it was never verified. Rejected once every world ran on belljar at or above each bound.
- **The microVM booted over the userland pack instead of the guest image.** It would need the guest agent added to the root and keep libkrun and its patches, for a machine no measured world needs. Rejected.
- **Drop the microVM before the gaps closed.** A world that made a system call belljar did not answer would have had no machine, and the comparison no baseline. Rejected then; the removal waited for the criteria.
- **The guest image's clone as the belljar tier's root.** Every run cloned the image and checked its digest twice. Rejected for the pack's image, shared, which no run copies.
- **The userland pack locked beside the policy.** The policy names the toolchains its project asks for; the root is ampoule's. Rejected for ampoule's own lock in the packs' folder.
- **The install world rooted in the guest image** (`Vm::with_image_root`): the solution while potion's plans ran busybox's tools and `apk` called `mount`, which belljar did not answer. Rejected once the userland holds every command the plans run and belljar answers `mount`.
- **The bootstrap root kept in the packs' folder,** with a stamp checked at each use. It serves only until the userland pack is kept. Rejected for one written per sandbox and removed with it.
- **The tier in the policy file.** A policy says what a world may reach, not what runs it. Not taken.
- **A pack as a read-only grant of potion's tree.** potion's tree is not kept on the machine. Rejected for the image read in place.
- **A grant's disk written for the world.** The runner packs a grant's folder itself, so the disk would be read again. Rejected for a share.
- **A layer workspace of carboy's own,** its changes kept as a carboy layer. The layer workspace would need a second reading. Rejected for overlayfs's form.

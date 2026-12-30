+++
id = "chrysopoet/ampoule/kk9u"
area = "design"
needs = ["chrysopoet/ampoule/cz6e", "chrysopoet/ampoule/nbn5"]

[[claim]]
id = "c1"
text = "A world boots over its root image with the relay, the sandbox's copy and every grant a share, and the receipt's start checks of the machine's build"
check = "test crates/ampoule-consumer/tests/world.rs::a_world_boots_over_its_root_image_with_the_relay_and_every_grant_a_share"

[[claim]]
id = "c5"
text = "On a real belljar guest a disk's carboy image is seen at its guest path, reported as a read-only mount, runs its program, and refuses a write in the world; its image is unchanged"
check = "test crates/ampoule-belljar/tests/machine.rs::a_disk_is_seen_at_its_guest_path_and_takes_no_write"

[[claim]]
id = "c6"
text = "A disk's carboy image is placed into the world's image at its guest path with its contents, modes and links as they are, and bytes that are not an image are refused"
check = "test crates/ampoule-belljar/src/compose.rs::a_disk_image_is_packed_at_its_guest_path_with_its_entries_as_they_are"

[[claim]]
id = "c7"
text = "ampoule vm run runs a world, writes and applies its copy, and a policy with a host runs too"
check = "test crates/ampoule-cli/tests/cli.rs::a_real_run_runs_with_or_without_a_host"

[[claim]]
id = "c9"
text = "The runner is ampoule-belljar-runner beside the ampoule binary"
check = "test crates/ampoule-data/tests/locations.rs::the_runner_is_the_one_beside_the_binary"

[[claim]]
id = "c10"
text = "Before the removal, vm run of a command that does nothing ended at least 25 % sooner on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland wall_time auto-start microvm-start"
bound = "{'min_gain_percent': 25}"

[[claim]]
id = "c11"
text = "Its world's peak footprint was at least 60 % lower on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland peak_footprint_bytes auto-start microvm-start"
bound = "{'min_gain_percent': 60}"

[[claim]]
id = "c12"
text = "Before the removal, vm run of a read of 2,000 files of the project ended at least 15 % sooner on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland wall_time auto-read microvm-read"
bound = "{'min_gain_percent': 15}"

[[claim]]
id = "c13"
text = "Its world's peak footprint was at least 40 % lower on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland peak_footprint_bytes auto-read microvm-read"
bound = "{'min_gain_percent': 40}"

[[claim]]
id = "c14"
text = "A world with a host, a host port or a host socket boots with the relay and its links"
check = "test crates/ampoule-consumer/tests/world.rs::a_world_with_a_host_a_port_or_a_socket_boots_with_the_relay_and_its_links"

[[claim]]
id = "c15"
text = "vm shell runs a program on a terminal in a world"
check = "test crates/ampoule-cli/tests/cli.rs::a_real_shell_runs_a_program_on_a_terminal"

[[claim]]
id = "c16"
text = "A run's changes under a layer reach its upper folder in overlayfs's form, the next world sees the caller's folder under them, and the layer workspace lists and applies them"
check = "test crates/ampoule-belljar/tests/overlay.rs::a_runs_changes_under_a_layer_reach_its_upper_folder_and_the_layer_workspace_applies_them"

[[claim]]
id = "c17"
text = "Rust's, Node's and Go's packs install through potion's install world and are kept whole"
check = "command cargo build --release -p ampoule-belljar --bin ampoule-belljar-runner && cargo test -p ampoule-install --test install rusts_nodes_and_gos_packs_install_on_the_belljar_tier -- --ignored --exact"

[[claim]]
id = "c18"
text = "A missing runner is sandbox_unavailable naming it, before anything is made"
check = "test crates/ampoule-vm/tests/root.rs::a_missing_runner_is_sandbox_unavailable_naming_it"

[[claim]]
id = "c19"
text = "A world runs sh, git and the userland's C toolchain with no guest image on the machine, rooted in potion's userland pack, whose image the receipt names"
check = "test crates/ampoule-cli/tests/cli.rs::a_world_runs_sh_git_and_a_toolchain_with_no_guest_image"

[[claim]]
id = "c20"
text = "A world rooted in an image takes its writes and removals in its root folder in overlayfs's form, reads the image and a pack in place, and sees the host's edits in a grant at the next command"
check = "test crates/ampoule-belljar/tests/machine.rs::a_world_rooted_in_an_image_keeps_its_changes_in_its_root_folder"

[[claim]]
id = "c21"
text = "Before the removal, vm run of a write of 2,000 files into the project ended at least 50 % sooner on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland wall_time auto-write microvm-write"
bound = "{'min_gain_percent': 50}"

[[claim]]
id = "c22"
text = "A pack that passed its check is read again only once its files change, and an image changed in place fails its next check"
check = "test crates/ampoule-packs/tests/packs.rs::a_checked_pack_is_read_again_only_once_changed"

[[claim]]
id = "c23"
text = "Before the removal, vm session on a kept copy, of a read of 2,000 files, ended at least 50 % sooner on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland-kept wall_time auto-kept microvm-kept"
bound = "{'min_gain_percent': 50}"

[[claim]]
id = "c24"
text = "Its process tree's peak footprint was at least 35 % lower on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland-kept tree_peak_footprint auto-kept microvm-kept"
bound = "{'min_gain_percent': 35}"

[[claim]]
id = "c25"
text = "Before the removal, vm run of a write of 2,000 files held a peak footprint at least 35 % lower on belljar than on the microVM"
check = "measurement ampoule-tier-choice-userland peak_footprint_bytes auto-write microvm-write"
bound = "{'min_gain_percent': 35}"

[[claim]]
id = "c27"
text = "With no userland pack kept there is no root to fall back to, and an install world's sandbox writes potion's bootstrap root and never asks an install world"
check = "test crates/ampoule-vm/tests/root.rs::no_userland_pack_is_no_root_and_an_install_root_writes_the_bootstrap"

[[claim]]
id = "c28"
text = "On a fresh machine, with no guest image and no pack, ampoule vm run builds the userland from the bootstrap root and Rust's, Node's, Go's and Python's packs in worlds rooted in it, runs them as shared images, and a Rust project builds and runs"
check = "command cargo build --workspace && cargo test -p ampoule-cli --test cli vm::a_fresh_machine_builds_every_pack_with_no_guest_image_and_a_rust_project_builds -- --ignored --exact"

[[claim]]
id = "c29"
text = "No guest image, libkrun build, microVM machine, guest agent or image crate is left, and no crate depends on one"
check = "test crates/ampoule-cli/tests/architecture.rs::no_guest_image_or_microvm_is_left"
+++
# The VM sandbox runs every world on belljar, over potion's userland pack, and the microVM is removed

## Context

ampoule's VM sandbox had two tiers of its machine port: the microVM, a Linux guest with its own kernel booted from ampoule's guest image ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), and the belljar tier, a process VM with no guest kernel ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). The project's ADR db9u asks that a world run with no guest image. The core chose the belljar tier whenever the sandbox had it and kept the microVM as the fallback and the comparison baseline, to be removed once every gap of the belljar tier was closed in belljar, the belljar tier met each bound below on every world the microVM ran, and no tier booted the guest image.

All three now hold. belljar answers every system call the workloads make, a FIFO and a socket node, `mount`, a terminal's name, a layer of 4 GiB, an image over a base and shared images. Every world, the install world's included, roots in potion's userland pack, which holds a shell, coreutils, git, a C compiler and every command potion's plans run. The measurements below meet their bounds.

## Current State

### One machine

- **The VM sandbox has one machine, belljar's** (`ampoule-belljar`). The microVM's machine and runner (`ampoule-krun`), its guest agent (`ampoule-agent`), the guest image (`image/`, `ampoule-image`, the image's fetch and archive) and ampoule's libkrun build (`libkrun/`) are deleted (claim c29).
- **No tier is chosen.** `TierChoice`, `choose_tier`, `BelljarPorts`, `Request::tier`, and the command's `--tier` and `AMPOULE_TIER` are gone: with one machine there is nothing to name, and one way to run a world.
- **A system without a belljar platform has no VM sandbox:** `Vm::prepare` refuses it with `sandbox_unsupported` before anything is made (its test runs on such a system, in the Linux container of the project's cross-system check), and a missing runner with `sandbox_unavailable`, naming the file (claim c18). Today that is every system but macOS on Apple silicon; belljar's KVM and Windows platforms are one adapter of the machine port each, later. The native sandbox is unchanged.
- **What belljar cannot answer is known only when a command runs:** a system call it does not answer, or a command kept while a sibling is busy, is `tier_unsupported` with its feature then.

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

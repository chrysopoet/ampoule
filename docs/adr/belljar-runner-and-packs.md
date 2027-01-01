+++
id = "chrysopoet/sandbox/belljar-runner-and-packs"
area = "design"
needs = ["chrysopoet/sandbox/sandbox-architecture"]

[[claim]]
id = "c1"
text = "Every crate in poet-sandbox obeys consolidated workspace dependency rules with zero legacy potion, external carboy, or sibling relative path dependencies."
check = "test crates/poet-sandbox-cli/tests/architecture.rs::no_potion_or_carboy_or_sibling_path_dependencies_are_left"

[[claim]]
id = "c2"
text = "No guest image, libkrun build, microVM machine, guest agent, legacy image crate, or standalone erofs writer remains."
check = "test crates/poet-sandbox-cli/tests/architecture.rs::no_guest_image_or_microvm_is_left"

[[claim]]
id = "c3"
text = "Every case of the machine contract passes on the poet-vm tier, including read-only grants, streaming output, overlays, and terminals."
check = "test crates/poet-sandbox-engine/tests/machine.rs::the_machine_contract_passes_for_the_belljar_tier"

[[claim]]
id = "c4"
text = "Runner protocol mismatches, usage refusals, missing platforms, and unsigned Apple silicon runners each produce distinct typed errors with clear entitlement diagnostics."
check = "test crates/poet-sandbox-engine/tests/runner.rs::runner_signature_diagnosis"

[[claim]]
id = "c5"
text = "Consolidated poet-sandbox-packs builds, locks, verifies by stamp/mtime, and caches toolchain packs as read-only disk images without a hand-maintained catalog."
check = "test crates/poet-sandbox-packs/tests/packs.rs::an_unlocked_pack_is_installed_kept_as_an_image_and_locked"

[[claim]]
id = "c6"
text = "poet-sandbox-image produces deterministic bit-identical images and EROFS sidecars pinned by producer version using poet-vm-image, poet-vm-layer, and poet-vm-erofs."
check = "test crates/poet-sandbox-image/tests/carboy.rs::the_producer_is_pinned_to_the_bytes_it_writes"

[[claim]]
id = "c7"
text = "A copy read with the shared directory walk matches the workspace contract model of generated edits and keeps no duplicate walker."
check = "test crates/poet-sandbox-clone/tests/contract.rs::a_copy_read_with_layer_walk_matches_the_model_of_generated_edits"

[[claim]]
id = "c8"
text = "Warming the receipt key in parallel with world boot preserves signature verification and identical public keys."
check = "test crates/poet-sandbox-receipt/tests/receipt.rs::a_warmed_key_signs_a_receipt_that_verifies_and_has_the_same_public_key"

[[claim]]
id = "c9"
text = "Caller-supplied cold read-ahead byte ranges are passed once at runner startup for both worlds and clones via HvfPlatform::read_ahead_image without retaining state in poet-vm."
check = "test crates/poet-sandbox-engine/tests/runner.rs::cold_read_ahead_ranges_are_passed_once_at_startup_for_world_and_clone"

[[claim]]
id = "c10"
text = "Gap-bounded read-ahead coalescing merges adjacent extents up to 64 KiB without bridging 256 KiB gaps, and carboy_metadata extracts the exact carboy v2 [0, data_off) prefix from the 256-byte header alone."
check = "test crates/poet-sandbox-engine/tests/runner.rs::cold_read_ahead_coalescing_and_carboy_metadata_prefix_bounds"
+++

# Belljar Process-VM Runner, Consolidated Toolchain Packs, and Single-Clone Builds

## Current State

`ampoule`'s VM sandbox runs exclusively on `belljar` (`ampoule-belljar`), with all microVM/`libkrun`/guest-agent/custom-guest-image code deleted and all dependencies pinned for standalone single-clone builds:

- **Single machine adapter (`ampoule-belljar` + `ampoule-belljar-runner`):**
  - Each guest runs in a dedicated `ampoule-belljar-runner` helper process located beside the `ampoule` binary (or in sibling `../libexec`) and signed with `com.apple.security.hypervisor` on Apple silicon. Running in a child process avoids requiring the hypervisor entitlement on library callers and supports concurrent sessions.
  - The host passes `--protocol N` first; unknown flags exit 2 (`runner_refused`), protocol mismatches exit 5 (`runner_mismatch`), missing platforms exit 3 (`sandbox_unsupported`), and an unsigned runner self-checks `com.apple.security.hypervisor` via `Security.framework` and exits 6 (`sandbox_unavailable` with signing guidance) before launching a VM.
  - Unimplemented guest syscalls report `tier_unsupported` with the syscall number.
- **Image composition, incremental refresh, overlays, and networking:**
  - Every world roots in the userland pack as shared image 0 (`--root-image`, locked in `root.lock`), with toolchain packs mounted as additional read-only shared images (`/toolchains/<kind>`). On a fresh machine with no cached userland pack, `Vm::with_install_root` builds a temporary bootstrap root from pinned packages.
  - Before each session turn, the runner refreshes host grants incrementally over the line base image so commands see host edits without repacking unchanged data.
  - Workspace layers use overlayfs conventions (`ampoule-upper`: whiteouts, opaque xattrs, mode attributes) so `LayerWorkspace` reads changes in proportion to writes rather than project size. Copy snapshots use `belljar-image`'s bulk directory walk (`getattrlistbulk` on macOS) with zero duplicate walkers.
  - Outbound connections cross `belljar`'s boundary port to the `spile` relay socket or granted loopback ports (`ECONNREFUSED`/`ENETUNREACH` otherwise); the relay CA is appended to a copy of the root image's trust bundle. World peak memory is reported separately as `world_peak_memory_bytes`.
- **Background receipt key warming (`ReceiptKey::warm`):** `Vm::prepare` warms the hybrid signing key on a background thread while the world boots, hiding ~18–20 ms of one-time setup latency on short runs.
- **One-shot cold image read-ahead (`BelljarMachine::with_read_ahead` / `--read-ahead`):** callers can pass `ReadAheadRange` byte ranges (e.g., coalesced `poet_vm_image::ReadSet::ranges` tuples across `Image`, `Base`, or `Shared(idx)`). Both world and clone runners issue a single `HvfPlatform::read_ahead_image` (`F_RDADVISE`) call on startup before accepting requests, adding `0.000 MiB` extra footprint and retaining zero read-set state inside `poet-vm`. `ReadAheadRange::coalesce` merges adjacent ranges up to `DEFAULT_READ_AHEAD_MAX_GAP_BYTES` (64 KiB) without bridging `>= 256 KiB` inter-cluster gaps, `ReadAheadRange::carboy_metadata` / `for_cold_shared` derives the exact carboy v2 metadata prefix `[0, data_off)` from the 256-byte header alone, and `SwarmWave::cold_readahead_friendly()` caps parallel cold-pack launches at `max_in_flight = 4`.
- **Consolidated `ampoule-packs` and deterministic disk images (`ampoule-carboy`):**
  - Toolchain detection, lockfiles, store, and installers (`apk` userland, `rust`, `node`, `python`, `go`) live inside `crates/ampoule-packs` with zero `unsafe` code, replacing the retired standalone `potion` dependency and hand-maintained catalog. On macOS, case-sensitive packs build on a sparse case-sensitive APFS disk image.
  - `ampoule-carboy` implements `DiskWriter` using `belljar-image`, `belljar-layer`, and `belljar-erofs` (replacing `rust-fs-erofs`), stamping both image and sidecar SHA-256 digests plus a pinned producer version; verified packs skip re-hashing until metadata changes.
  - All external Wave-1 dependencies (`belljar`, `workroom`, `sequester`, `touchmark`, `spile`) are pinned by Git tags in `Cargo.toml` with optional `.cargo/config.toml.example` `[patch]` overrides for local co-development.

## Rationale & Trade-offs

- **Removing the microVM (`libkrun`) tier:** benchmarks (`ampoule-tiers`, `ampoule-tier-choice-userland`) showed `belljar` over the userland pack was 15–50%+ faster and 35–60%+ smaller in peak footprint across start, read, write, and kept-copy workloads while eliminating a guest kernel, custom `libkrun` patches, and guest-image maintenance. Trade-off: Linux and Windows have no VM sandbox until `belljar-kvm` and `belljar-whp` exist.
- **Overlayfs upper-folder format over image-diffing:** reading changes directly from `ampoule-upper` scales with guest writes instead of workspace size and avoids packing whole projects on startup.
- **Consolidating `ampoule-packs` and pinning Git tags:** guarantees a single `git clone` builds and tests offline without sibling checkouts while keeping `ampoule-packs` cleanly modularized.

## Verification

- `c1`–`c2`: `crates/ampoule-cli/tests/architecture.rs` enforces single-clone dependency isolation and zero remaining microVM, guest-image, catalog, or `rust-fs-erofs` artifacts.
- `c3`–`c4`: `crates/ampoule-belljar/tests/machine.rs` and `crates/ampoule-belljar/tests/runner.rs` verify the machine contract, overlays, networking, terminal signals, protocol errors, and entitlement self-checks.
- `c5`–`c8`: `crates/ampoule-packs/tests/packs.rs`, `crates/ampoule-carboy/tests/carboy.rs`, `crates/ampoule-clone/tests/contract.rs`, and `crates/ampoule-receipt/tests/receipt.rs` verify pack locking/caching, deterministic image/sidecar digests, workspace walk equivalence, and warmed-key receipt signing.

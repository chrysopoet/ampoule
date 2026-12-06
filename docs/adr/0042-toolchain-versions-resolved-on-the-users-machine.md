---
number: 0042
title: "Toolchain versions resolved on the user's machine and pinned in a lock"
type: decision
status: Proposed
date: 2026-12-06
amends: [0022, 0030, 0031]
needs: [0022, 0030, 0031]
---
# ADR 0042: Toolchain versions resolved on the user's machine and pinned in a lock

## Context

[ADR 0030](0030-toolchain-packs-as-built.md) built toolchain packs with a catalog that ships in the repository: a row for each tool, version and architecture, and a reviewed change for each new row. Two things make that a poor fit:

- **Versions change often.** A user who needs `go@1.27.5` waits for an ampoule release, or has no way to run it. The first catalog holds one version of each tool.
- **Users differ.** Each user and each project has its own set of tools and versions, and some tools (an internal build, a language with no row) will never be in a shared catalog.

Measured (2026-12-06, this Mac, aarch64, recorded with ledgerbook as `toolchain-resolve`, three runs per pack, spec in `measurements/adr-0042/`): `ampoule-toolchain-catalog` resolves a pack, from the vendor's checksums to the tree digest, in these times, on a connection that was not controlled:

| Pack | Median | Range |
|---|---|---|
| Node 26.14.0 | 3.3 s | 3.3–3.4 s |
| Go 1.27.4 | 6.1 s | 6.0–6.4 s |
| Rust 1.100.1 | 32 s | 24–50 s |

Rust took 7.5 s (6.7–23 s) in an earlier batch of three and 73–90 s in a batch for x86-64 (two runs each, `toolchain-resolve-x86_64`), while Node and Go did not move: the Rust figure is its download host's, not the tool's. In every run the tree digest equals the row of the shipped catalog, and the x86-64 packs gave the same digest in both runs, with no row to compare to. This is one machine, aarch64 and x86-64 packs resolved from it; other machines and connections are not measured.

The same day, the same machine (`sandbox-task-packs`, the task of ADR 0014's spike 1, five runs each after a warm-up): the host 30.8 s (30.0–32.5), the sandbox with the Rust and Zig packs 48.5 s (48.0–49.1), **58% slower**, the spreads apart. [ADR 0031](0031-the-c-compiler-pack.md) reports 23.9%, within ADR 0014's 25%, from a host that took 39.6 s that day; the sandbox is the same in both (49.1 s and 48.5 s). With the Rust toolchain in the image, ADR 0014 measured 38.0 s against a host of 32.7 s (16%). So on a quiet host the packs miss the 25% criterion.

The cause, isolated the same day (`sandbox-task-ram`, five runs each after a warm-up, spec `measurements/adr-0042/task-ram-spec.toml`):

| Setup | Median | Range | Against the host |
|---|---|---|---|
| Host | 33.1 s | 31.9–33.4 s | |
| Packs mounted, 4 GiB guest | 50.4 s | 49.8–50.6 s | +52% |
| Packs mounted, 8 GiB guest | 49.7 s | 48.7–50.9 s | +50% |
| Packs copied into the guest's memory first, 8 GiB, copy included | 33.3 s | 32.5–34.2 s | +0.7%, within the host's spread |
| The copy alone | 4.4 s | 4.4–4.5 s | |

The mount is the cause: the same base, linker and tools, run from the guest's memory, take the host's time (28.9 s without the copy). The size of the guest's memory is not. All 25 runs passed with the changeset exact.

The download of the official images' layers against the packs' archives (`toolchain-source-size`, registry manifests against the archives' `Content-Length`): Node 441 MB (87 MB slim) against 63 MB, Go 309 MB against 67 MB, Rust 565 MB (289 MB slim) against 174 MB.

What is worth keeping is already built and measured: a pack is fetched by the host, checked by the vendor's SHA-256 and by the digest of its tree, mounted read-only, and named in the receipt. Two packs add 26 ms to a run, within the noise (ADR 0030). The part that does not fit is who supplies the digests, and when.

## Decision

### Resolve on the user's machine, pin in a lock

- **Ampoule ships no list of versions that a run depends on.** The code that turns `TOOL@VERSION` into rows (the vendor's checksums, the download, the assembly, the tree digest) is the code of `ampoule-toolchain-catalog` (ADR 0030), and it runs on the user's machine as `ampoule toolchain lock TOOL@VERSION`.
- **The rows go in a lock,** a file beside the policy, written by that command and never by hand. A run reads the policy's exact versions ([ADR 0022](0022-toolchain-packs.md): a run reads nothing else) and takes each pack's rows from the lock. A version with no row in the lock is `toolchain_unknown`, and its message names the command above. Nothing is resolved or downloaded during a run.
- **Updating is deliberate.** A newer version is a new `ampoule toolchain lock`, and a change of the policy. No run changes its toolchain because a vendor published a release or a project file changed.
- **The packs are shared.** They stay in `~/.chrysopoet/ampoule/toolchains/<digest>/`, by digest, so users and projects with different versions share what they have in common.

### What the shipped catalog becomes

- **The shipped catalog is a seed of reviewed rows,** not the list of what is allowed. Its first rows (Node, Go, Rust, the C compiler pack) stay, so the common case needs no resolving and its digests were reviewed by a person. A row found on the user's machine is marked in the lock as resolved here, and the receipt says which.
- **Why a lock and not the policy holding digests:** the policy is TOML a person edits; digests are written by a machine. The policy stays the one place a run's inputs are named, and the lock only says what those names mean.

### A pack the vendors do not publish

- **An `archive:` entry** names a URL and its SHA-256, for a toolchain no adapter knows (`toolchains = ["archive:https://…#sha256=…"]`). It is fetched and checked as any pack is, and its tree digest goes in the lock.
- **Trust.** A reviewed row's trust is a reviewer's. A resolved row's trust is the vendor's checksum, taken once and then fixed by the lock: a release that was bad when first resolved is pinned bad. The receipt shows this difference, so a caller can refuse resolved rows.

## Consequences

**Positive**
- A new version is one command, not an ampoule release: seconds, and for Rust up to a minute and a half on the days its host was slow. Any tool with an archive can be named.
- Each user's and each project's set of versions is only its own lock.
- A run still needs no network, and the receipt still names each pack's digest.

**Negative**
- Trust for a resolved row moves from a reviewer to the vendor's published checksum, taken at the moment of locking.
- The vendor's adapters (Node, Go, Rust) stay in the code, and a vendor changing its release format breaks resolving, not running.
- The receipt format changes (a field for how a row was obtained). Backwards compatibility is not a requirement for now.

## Alternatives considered

- **Official OCI images as the source** (registry client on the host, the image's layers unpacked into a pack). Not chosen: the layers to download are 1.4 to 7 times the archives' size, and a registry client is a new dependency. It stays the best way to support a tool with no archive adapter, and is an open question.
- **A prepare step with network that installs into a cache volume, then an offline run.** Not chosen: the receipt would record what was observed, not what was pinned beforehand.
- **Installing through the policy's proxy during the run.** Rejected in ADR 0022 and still: downloaded in every run, and no digest before the run.
- **The image as the toolchain** (a run takes any image by digest). Not chosen: a full clone for each image, and no sharing between languages.
- **Nix.** Not chosen: a heavy dependency and a concept for users to learn, and nixpkgs is a catalog someone else keeps.
- **Packs as read-only disks (squashfs or erofs) instead of a virtio-fs mount.** Not decided here, and the case for it is measured: the mount costs about 16 s of a 33 s task, and a copy into memory removes it at 4.4 s and several GiB of guest memory for each run. A disk should give the same speed with neither cost, but it is not measured: the built runner has only virtio-fs, so a disk is a feature of its own, and its own ADR.
- **Reading `go.mod` or `.nvmrc` at each run.** Rejected in ADR 0022: a run would change when a project file did.

## Open questions

- **How the packs reach the guest.** The mount misses ADR 0014's criterion by 50 to 58 points of the host's time; a copy meets it. This decision does not change the mount, and is not complete until a new ADR does, or the owner relaxes the criterion. The choices are a disk (the case above), a copy into memory at the start of each run, or leaving it.
- **The lock's place and name,** for the owner. Proposed: beside the policy file.
- **Whether to add the OCI source** for tools without an archive adapter, and the field check that precedes it: how mise, asdf, devcontainer features and Nix pin and update versions, and which vendors sign their releases. The field check of other tools is not done (those facts are from ADR 0030 and 0022, read 2026-12-06); the cost and the reproducibility of resolving are measured, above.
- **Whether a policy can forbid resolved rows,** so a caller who trusts only reviewed rows gets that by default.

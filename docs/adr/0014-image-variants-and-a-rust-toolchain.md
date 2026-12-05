---
number: 0014
title: "Image variants, a Rust toolchain image, and the last criteria of the command sandbox"
type: piece
status: Approved
date: 2026-12-05
amends: [0006]
needs: [0005, 0006, 0011, 0013]
---
# ADR 0014: Image variants, a Rust toolchain image, and the last criteria of the command sandbox

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

The image has Alpine's minirootfs and the agent, and no toolchain. [ADR 0005](0005-the-command-sandbox.md) and [ADR 0006](0006-the-guest-image-is-reproducible.md) leave open which toolchains the image ships, and [ADR 0013](0013-the-command-sandbox-against-its-criteria.md) left three criteria waiting for one: the task of spike 1 (`cargo test` of a Rust project) at most 25% slower than on the host, its changeset exact in 100 of 100 runs, and a secret scan over 100 runs.

What was found:
- **Alpine 3.22's Rust is 1.87,** older than the `rust-version` (1.89) of the products of the project. Alpine 3.23.8 has Rust 1.91.1.
- **Alpine's packages install offline into the tree,** with the tree's own `apk` run in a `chroot` in the pinned builder, from files given to it; `apk` checks each file's signature with Alpine's keys, which the minirootfs holds. Two builds gave the same tree except `/var/log/apk.log`, which holds times.
- **ADR 0006 already says how a toolchain is pinned:** each package file by name and SHA-256, as more entries of the lock.

## Decision

### Variants

- **An image is built for a variant.** `base` is the minirootfs and the agent, as before. A variant adds a set of Alpine packages. `image/build [VARIANT]` builds one; the default is `base`.
- **Each variant has its own digest,** pinned in the lock as `image-sha256 VARIANT ARCH DIGEST`, and its own folder, named by its digest. A policy names its image by digest, so it chooses its variant that way. Nothing changes in the code that reads a policy or finds an image.
- **The base moves to Alpine 3.23** (minirootfs 3.23.8), so every variant has one base.

### Packages

- **Each package file is pinned** as `package VARIANT ARCH URL SHA256`. The build downloads each one, checks it against the lock before anything uses it, and stops naming the variant when one differs.
- **They are installed by the tree's own `apk`,** in a `chroot` in the pinned builder, with no network and no repositories, from the pinned files only. `apk` checks their signatures with the keys in the tree. The device node `apk`'s scripts need and its log are removed after, so the tree has only files, folders and links, and no time.
- **`image/lock-packages VARIANT PACKAGE...`** pins a variant: it resolves the packages and what they need with `apk` in a pinned resolver container (`resolver-image`), downloads each, and writes their lines into the lock. The image digest is then pinned from a build, as for `base`.
- **One variant is shipped: `rust`,** with `rust`, `cargo` and `build-base` (41 files, 625 MB installed).
- **Pins for the machine's architecture.** The packages and the image digests are pinned for arm64. x86-64 needs a machine of that architecture, as ADR 0006 already says of its digest.

### The criteria, measured with ledgerbook

The task of spike 1: a copy of this repository at `f5d6102` without `target` or `.git`, with its crates vendored (314 MB) and granted read-only at `/vendor`; a line appended to `lib.rs` and `spike.rs` added; `cargo test --workspace --offline --locked` with a cold target (a new folder on the host, `/tmp` in the guest). Workspace `ampoule`, measurement `sandbox-task`, condition `tool=ampoule`.

| Criterion (ADR 0005) | Result | Met |
|---|---|---|
| The task passes in the guest, at most 25% slower than on the host | Host 32.7 s median (31.5–33.7, 5 runs; 15 processors, Rust 1.100). Guest with 14 processors 38.0 s (37.8–38.3, 3 runs): 16% slower. Guest with 8 processors 41.7 s (41.7–41.9, 5 runs): 28% slower | yes, with the guest given the host's processors less one |
| The changeset exact in 100 of 100 runs of the task | Group `changeset-100`, 14 processors: the changeset was exactly the two changes in 100 of 100 runs, and every run passed (36.9 s median, 36.0–41.2) | yes |
| In 100 runs, the real value 0 times in the VM process's memory and its disk, with a positive control that finds the placeholder | Measurement `sandbox-secret-scan`, sandboxlab's `vmscan` while the guest waits after its request: the real value 0 times in memory and 0 on disk in each of 100 runs; the placeholder 10 to 12 times in memory and once on disk in each | yes |

- **The guest's compiler is older than the host's** (1.91 against 1.100), so the task compares two compilers as well as two machines. The figures are recorded as they are.
- **A guest with fewer processors than the host is slower by more than the criterion allows.** A caller that wants host speed gives the guest the host's processors in its policy.

## Consequences

**Positive**
- A command can build and test a Rust project in the sandbox, from pinned, signed packages.
- Every criterion of ADR 0005 is now measured on the product.
- A new toolchain is one `lock-packages` and one pinned digest, with no code change.

**Negative**
- The `rust` image is 625 MB: its clone and its digest cost more for each run than `base`'s. Its digest took 150 ms median (138–160, measurement `image-digest`, group `rust`, while another measurement ran), past the 100 ms at which [ADR 0011](0011-the-image-of-a-run.md) said a stored result would be considered.
- Every package of every variant is pinned file by file, so a lock update touches tens of lines, and a mirror that drops a file breaks the build until the lock is updated.
- Only arm64 is pinned.

## Alternatives considered

- **Rust from rustup's tarballs** on the 3.22 base, for a newer compiler. It mixes two sources of signed files, and still needs Alpine's `build-base` for linking. Rejected: Alpine 3.23 has a recent enough Rust.
- **One image with every toolchain.** Each run would clone and hash what it does not use. Rejected.
- **The caller's own toolchain, granted from the host.** The host's toolchains are macOS programs, which a Linux guest cannot run. Rejected.
- **`apk add --root` from an Alpine container.** It needs a second builder image for the install. Rejected: the tree's own `apk` in a `chroot` uses what the tree already has.
- **Disabling `apk`'s scripts.** Fewer moving parts, but a package that needs its script would be half installed. Rejected; the device node they need is removed after.

## Open questions

- **Which other toolchains to ship** (Node, Python, Go). Each is a variant with its own pins, added when a caller needs it.
- **x86-64 pins,** on a machine of that architecture.
- **The cost of a large image for each run:** the `rust` image's digest is past ADR 0011's 100 ms, so how often the digest is checked is now to be decided again, in its own ADR.

---
number: 0032
title: "The libc measured: a glibc base image from Wolfi's packages, and the agent as the first process"
type: decision
status: Approved
date: 2026-12-05
amends: [0006, 0014, 0024]
needs: [0006, 0011, 0014, 0024]
---
# ADR 0032: The libc measured: a glibc base image from Wolfi's packages, and the agent as the first process

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 7 measures the libc before an image is published, with the owner's rule: if official Rust or Node builds fail on musl, the base moves to a glibc distribution, and this ADR says which (such as Debian slim or Wolfi). Toolchains are packs of official builds ([ADR 0024](0024-toolchain-packs.md)), so the base's libc decides which official builds can run.

### The measurement (2026-12-05, this Mac, aarch64)

Each official build was downloaded, checked against its publisher's SHA-256, and run in a sandbox session on the current base (Alpine 3.23, musl), and in a container of each glibc candidate:

| Official build | Alpine base (musl) | Debian 13 slim, Wolfi base (glibc) |
|---|---|---|
| Node 26.14.0 `linux-arm64` (nodejs.org) | does not start: no glibc loader | starts once `libatomic.so.1` is there |
| Node 26.14.0 `linux-arm64-musl` | only on unofficial-builds.nodejs.org; needs `libgcc_s` | — |
| Rust 1.100.1 `aarch64-unknown-linux-gnu` | does not start | `rustc -V` and `cargo -V` run; linking needs a C linker |
| Rust 1.100.1 `aarch64-unknown-linux-musl` (official) | needs `libgcc_s.so.1`, which the base lacks | — |
| Go 1.27.4 `linux-arm64` | runs, and `go run` builds | runs |

nodejs.org publishes no official musl build for arm64, so an official Node build fails on musl, and by the owner's rule the base moves to glibc.

### The candidates

| | Debian 13 slim | Wolfi |
|---|---|---|
| Size of the root (with the agent) | 103 MB, 3272 entries | 17 MB, 420 entries (`wolfi-base`); the chosen packages below are about 15 MB |
| How it is pinned | a container image by digest, or `.deb` files from snapshot.debian.org, which keeps every version for good | `.apk` files by URL and SHA-256 from packages.wolfi.dev, signed with Wolfi's key; the index kept 27 versions of glibc back to 2.36 (read 2026-12-05), but no permanence is promised |
| How packages are installed | dpkg: a new path in the build | apk, as the build already does for Alpine ([ADR 0014](0014-image-variants-and-a-rust-toolchain.md)) |
| Tools the first process needs (`mount`, `ip`) | `mount`, no `ip` | `busybox-full` has `mount` and `wget`, no `ip` |

## Decision

- **The base image is assembled from Wolfi's packages:** `wolfi-baselayout`, `ca-certificates-bundle`, `glibc`, `ld-linux`, `glibc-locale-posix`, `libgcc`, `libatomic`, `libstdc++` and `busybox-full`, with what they need, each pinned in `image/lock` by URL and SHA-256 (`package base ARCH URL SHA256`). Wolfi signs its index, not each package, so the trust is the lock: `image/lock-packages` takes each file through apk, which checks it against the signed index, and the build checks every file against its pinned digest before apk installs them, offline and as given, into an empty tree in the pinned Wolfi container. Alpine's minirootfs goes, and with it the `minirootfs` kind of the lock.
- **The agent is the guest's first process.** It does what `vinit` did: it mounts `/proc`, `/sys`, `/dev` and `/tmp`, mounts the host folders `AMPOULE_MOUNTS` names, and removes the kernel's `dummy0` interface itself (over netlink), then serves. The image no longer needs `mount` or `ip`, so its first steps depend on no distribution's tools; `vinit` goes. A step that fails leaves the guest refused by the start checks, as before.
- **The `rust` variant goes.** Languages come as packs ([ADR 0024](0024-toolchain-packs.md), [ADR 0026](0026-one-list-of-what-comes-next.md) item 8), where [ADR 0014](0014-image-variants-and-a-rust-toolchain.md)'s criteria are measured again; until then there is no Rust in the guest. `image/build` builds the one image, and `image/lock-packages PACKAGE...` pins its packages.
- **Debian slim is rejected** for its size (six times Wolfi's) and a second way of installing packages. Its permanent archive is the one thing it does better; against Wolfi pruning a version, the build keeps every download by digest, and a published image ([ADR 0026](0026-one-list-of-what-comes-next.md) item 9) is fetched, not rebuilt.

### Criteria

| Criterion | How it is checked |
|---|---|
| The official Node, Rust (gnu) and Go builds start in a guest of the new base | Measured in a sandbox session, recorded with ledgerbook |
| The image is reproducible: two builds from nothing give the pinned digest | `image/test.sh --build` |
| Every real-machine test passes on the new image, and a run costs no more than on the old one (within the spread) | The real-VM tests; `sandbox-session` measured again |

**Measured** (2026-12-05, this Mac):

- On the new image (`c5441fb9`, 12 MB, 377 entries), in a sandbox session with the default policy: official Node 26.14.0 starts (glibc 2.44), official Rust 1.100.1 gnu `rustc -V` and `cargo -V` run, and Go 1.27.4 `go run` builds and runs; recorded with ledgerbook as `image-libc`, with the musl results beside them. The first build of the image lacked `zlib`, which `rustc` needs; the measurement found it, and the package list has it.
- Three builds, one from nothing in an empty folder, gave the same digest; two differences were found and removed on the way: ldconfig's `aux-cache` (times and inodes), and `/etc/shadow` at mode 000, which the owner on the host could not read.
- Every real-VM test passes on it (`ampoule-krun` 23, `ampoule-cli` 9). The one that powered the guest off used busybox's `poweroff`, which Wolfi's busybox lacks; it now uses `/proc/sysrq-trigger`.
- A run costs no more: `sandbox-session`, ten runs each, median 212 ms for one run (231 on the Alpine image) and 238 ms for a session of ten commands (240).

**Not verified:** x86-64 (no machine; its packages and digest are not pinned), Linux and Windows hosts.

## Consequences

**Positive**
- Official Node, Rust and Go builds can run as packs, with no rebuild and no compatibility layer.
- The guest starts with the agent alone, whatever the distribution.

**Negative**
- Until item 8, the guest has no Rust, and `cargo build` in a sandbox session needs a pack that does not exist yet.
- The image digests change, and a policy that names the old ones fails with `image_mismatch` until it is changed.
- Wolfi is a rolling distribution: pinning a newer set of packages may change more than one asked for.

## Alternatives considered

- **Keeping Alpine, with `libgcc` added and the unofficial musl Node build.** Rejected: the owner's rule is about official builds, and Node's arm64 musl build is not one.
- **A compatibility layer (gcompat) on Alpine.** Rejected by the owner in ADR 0026 among the options weighed.
- **Debian slim.** Rejected above.
- **Keeping `vinit` and adding `iproute2` and util-linux to the image.** Rejected: more packages in every image for two system calls the agent can make.

## Open questions

- None for this piece. Which linker the Rust pack brings (the C compiler pack, or `rust-lld`) is item 8's.

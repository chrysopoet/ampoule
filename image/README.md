# image

The guest images of the sandbox, and the scripts that build them ([ADR 0006](../docs/adr/0006-the-guest-image-is-reproducible.md), [ADR 0014](../docs/adr/0014-image-variants-and-a-rust-toolchain.md)). An image is a folder: Alpine's minirootfs, the packages of its variant, the [agent](../crates/ampoule-agent/README.md) as `/sbin/ampoule-agent`, and `vinit`, the first process, which mounts `/proc`, `/sys`, `/dev` and `/tmp` and becomes the agent. Each run clones it and the guest boots the clone, so a command cannot change the image. `vinit` also mounts the host folders the guest was given, listed in `AMPOULE_MOUNTS`, and removes the kernel's `dummy0` interface, so the start checks find none.

## Variants

| Variant | Has | Size |
|---|---|---|
| `base` | Alpine 3.23's minirootfs (busybox, apk) | 9 MB |
| `rust` | also Rust 1.91 and cargo, and `build-base` (gcc, make, musl-dev) | 625 MB |

A policy names its image by digest, so it chooses a variant by the digest the lock pins for it.

## Build

```sh
image/build            # base
image/build rust
```

It needs Docker and the network, and prints the path of the folder. Every step runs in a container pinned by digest, so the host's tools do not matter. The folder goes to `$AMPOULE_IMAGES/<digest>/rootfs` (default `~/.chrysopoet/ampoule/images`); downloads are kept beside it, by digest.

## What is pinned

Everything is in [`lock`](lock): the builder, resolver and Rust container digests, the minirootfs for each architecture, every package file of each variant by URL and SHA-256, the epoch, and the digest of each finished variant for each architecture. The packages are installed by the tree's own `apk`, offline, which checks their signatures with Alpine's keys in the tree. A line of a kind the script does not know is refused, and so is any input that does not match. The build checks the base's digest before it uses it, and the finished image's digest against the lock; a difference stops it and names both. Updating a pin is one change to `lock`.

| Architecture | Pinned |
|---|---|
| aarch64 | `base` and `rust` |
| x86_64 | the minirootfs only; the packages and the image digests need a machine of that architecture |

## Pinning a variant's packages

```sh
image/lock-packages rust rust cargo build-base
```

`image/lock-packages VARIANT PACKAGE...` resolves the packages and what they need with apk in the pinned resolver container, downloads each, and writes one `package` line for each into `lock`, in place of the variant's lines for this architecture. Then `image/build VARIANT` builds it and prints the digest to pin as `image-sha256 VARIANT ARCH DIGEST`. It needs Docker and the network.

## The digest of a folder

`image/digest DIR` prints it, with ampoule's own digest program ([`ampoule-image`](../crates/ampoule-image/README.md), [ADR 0011](../docs/adr/0011-the-image-of-a-run.md)); it needs cargo, not Docker. It counts files, links, folders (an empty one too) and modes, and not owners or times. The build computes the image's digest with the same program, built in the pinned Rust container, and a run checks the same digest on its clone of the image before it boots.

## Where the build looks for workroom

ampoule depends on workroom by path while both are developed side by side, so the build mounts workroom's repository, read-only, from beside this one (`../../workroom/src`). Nothing of it goes into the image.

## Test

```sh
image/test.sh           # the digest script, the lock checks and the variant refusals, seconds
image/test.sh --build   # also two builds of base from nothing, the rust variant, the pinned digests, and a changed input; minutes
```

`--build` is in the local 30-minute group: it needs Docker and the network.

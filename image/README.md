# image

The guest image of the sandbox, and the scripts that build it ([ADR 0004](../docs/adr/0004-the-guest-image-is-reproducible.md), [ADR 0026](../docs/adr/0026-a-glibc-base-image.md)). The image is a folder: Wolfi's packages for a small glibc system (glibc, `busybox-full`, `libgcc`, `libatomic`, `libstdc++`, `zlib`, the CA bundle), so official Node, Rust and Go builds run in it, and the [agent](../crates/ampoule-agent/README.md) as `/usr/bin/ampoule-agent` (`/sbin` is a link to `/usr/bin`). The agent is the guest's first process: it mounts `/proc`, `/sys`, `/dev`, `/tmp` and the host folders, and removes the kernel's `dummy0` interface. Each run clones the image and the guest boots the clone, so a command cannot change the image. Languages come as toolchain packs ([ADR 0019](../docs/adr/0019-toolchain-packs.md)), not in the image.

| Size | Entries |
|---|---|
| 12 MB | 377 |

## Build

```sh
image/build
```

It needs Docker and the network, and prints the path of the folder. Beside the folder it writes `rootfs-ARCH.tar.gz`, the image's archive, the same bytes from every build ([ADR 0028](../docs/adr/0028-the-image-fetched-on-first-use.md)): the lock pins it as `image-asset base ARCH URL SHA256`, and a run on a machine with no image fetches it from that URL, a release asset of this repository, and checks it. The release is made by hand: a release named `image-<first 12 digits of the digest>` with the archive. Every step runs in a container pinned by digest, so the host's tools do not matter. The folder goes to `$AMPOULE_IMAGES/<digest>/rootfs` (default `~/.chrysopoet/ampoule/images`); downloads are kept beside it, by digest.

## What is pinned

Everything is in [`lock`](lock): the builder, resolver (Wolfi) and Rust container digests, every package file by URL and SHA-256, the epoch, and the digest of the finished image for each architecture. Wolfi signs its index, not each package, so the lock is the trust: each file came through apk's check against the signed index when it was pinned, and the build checks it against its pinned digest before apk installs it, offline, into an empty tree. A line of a kind the script does not know is refused, and so is any input that does not match. The finished image's digest is checked against the lock; a difference stops the build and names both. Updating a pin is one change to `lock`: ampoule compiles it in, and a policy that names no image runs the one it pins, so a rebuilt image needs no other edit ([ADR 0069](../docs/adr/0069-a-policy-without-a-digest-runs-the-builds-image.md)).

| Architecture | Pinned |
|---|---|
| aarch64 | the packages and the image |
| x86_64 | nothing yet; the packages and the image digest need a machine of that architecture |

## Pinning the packages

```sh
image/lock-packages wolfi-baselayout ca-certificates-bundle glibc ld-linux glibc-locale-posix libgcc libatomic libstdc++ zlib busybox-full
```

`image/lock-packages PACKAGE...` resolves the packages and what they need with Wolfi's apk in the pinned resolver container, downloads each, and writes one `package base ARCH URL SHA256` line for each into `lock`, in place of this architecture's. Then `image/build` builds it and prints the digest to pin as `image-sha256 base ARCH DIGEST`. It needs Docker and the network.

## The digest of a folder

`image/digest DIR` prints it, with ampoule's own digest program ([`ampoule-image`](../crates/ampoule-image/README.md), [ADR 0009](../docs/adr/0009-the-image-of-a-run.md)); it needs cargo, not Docker. It counts files, links, folders (an empty one too) and modes, and not owners or times. The build computes the image's digest with the same program, built in the pinned Rust container, and a run checks the same digest on its clone of the image before it boots.

## Where the build looks for workroom and sequester

ampoule depends on workroom and sequester by path while they are developed side by side, so the build mounts their repositories, read-only, from beside this one (`../../workroom/src`, `../../sequester/src`). Nothing of them goes into the image.

## Test

```sh
image/test.sh           # the digest script, the lock checks and the argument refusals, seconds
image/test.sh --build   # also two builds from nothing, the pinned digest, and a changed input; minutes
```

`--build` is in the local 30-minute group: it needs Docker and the network.

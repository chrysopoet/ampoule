# image

The guest image of the sandbox, and the script that builds it ([ADR 0006](../docs/adr/0006-the-guest-image-is-reproducible.md)). The image is a folder: Alpine's minirootfs, the [agent](../crates/ampoule-agent/README.md) as `/sbin/ampoule-agent`, and `vinit`, the first process, which mounts `/proc`, `/sys`, `/dev` and `/tmp` and becomes the agent. The guest sees it as its root, and each run clones it. `vinit` also mounts the host folders the guest was given, listed in `AMPOULE_MOUNTS`, and removes the kernel's `dummy0` interface, so the start checks find none.

## Build

```sh
image/build
```

It needs Docker and the network, and prints the path of the folder. Every step runs in a container pinned by digest, so the host's tools do not matter. The folder goes to `$AMPOULE_IMAGES/<digest>/rootfs` (default `~/.chrysopoet/ampoule/images`); downloads are kept beside it, by digest.

## What is pinned

Everything is in [`lock`](lock): the builder and Rust container digests, the minirootfs for each architecture, the epoch, and the digest of the finished image for each architecture. A line of a kind the script does not know is refused, and so is any input that does not match. The build checks the base's digest before it uses it, and the finished image's digest against the lock; a difference stops it and names both. Updating a pin is one change to `lock`.

| Architecture | Pinned |
|---|---|
| aarch64 | yes |
| x86_64 | the base only; the image digest needs a build on x86-64 |

## The digest of a folder

`image/digest DIR` prints it: the SHA-256 of a canonical tar of the folder, made by the pinned builder's GNU tar. Paths are in byte order, owner and group 0, every time the epoch, no access or change time. It counts files, links, folders (an empty one too) and modes, and not owners or times.

## Test

```sh
image/test.sh           # the digest and the lock checks, seconds
image/test.sh --build   # also two builds from nothing, the pinned digest, and a changed input; minutes
```

`--build` is in the local 30-minute group: it needs Docker and the network.

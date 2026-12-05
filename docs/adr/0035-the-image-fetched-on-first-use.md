---
number: 0035
title: "The image fetched on first use, from a release asset, through the packs' mechanism"
type: piece
status: Approved
date: 2026-12-05
amends: [0006, 0033]
needs: [0006, 0011, 0032, 0033]
---
# ADR 0035: The image fetched on first use, from a release asset, through the packs' mechanism

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 9 is [ADR 0023](0023-less-friction-for-an-agent-loop.md) I1: `vm run` fetches the image this build pins, on first use, so the golden path needs nothing but ampoule. The owner chose the place: this repository's release assets, trusted by the digest in `image/lock`; and one download-and-check mechanism for the image and the packs ([ADR 0033](0033-toolchain-packs-as-built.md)).

Facts (2026-12-05): the repository is private and has no release, so an asset cannot be fetched without signing in to GitHub until it is public or published elsewhere. The image is 12 MB in 377 entries; 230 of its 248 links are absolute (busybox's applets point at `/usr/bin/busybox`).

## Decision

- **`image/build` also writes the image's archive,** `rootfs-ARCH.tar.gz` beside the folder: the tree as a tar with its names sorted, the lock's epoch as every time and owners 0, gzipped without a name or a time, by the pinned builder, so two builds give the same bytes. The lock pins it: `image-asset base ARCH URL SHA256`, the URL being this repository's release asset `image-<first 12 digits of the digest>/rootfs-ARCH.tar.gz`. A build whose archive is not the pinned one stops.
- **A run with no image on the machine fetches it,** when the policy names the base image this build pins: the archive from the lock's URL, checked against its SHA-256, unpacked, and its tree checked against the image's digest, then moved into `images/<digest>/rootfs` in one rename. Another image is not fetched; it is reported missing, as before, naming `image/build`.
- **One mechanism:** `ampoule_toolchain::fetch_into` does it for a pack and for the image. The image's archive has a layout of its own, `root`: no top folder, and links may be absolute, since they are resolved in the guest; unpacking never follows a link, so where a link points cannot make it write outside the folder.
- **A failed fetch** is `sandbox_unavailable`, as a missing image is, with the cause and `image/build` named; a tree that is not the image's is `image_mismatch`.
- **Publishing the release is the owner's step** (outward-facing): a release named `image-c5441fb90711` with the archive `image/build` writes.

### Criteria

| Criterion | How it is checked |
|---|---|
| Two builds give the same archive | `image/build` checks it against the lock; built twice, once from nothing |
| A root archive keeps its absolute links and still cannot leave the folder | Unit tests |
| An image is fetched, checked, and a wrong archive keeps nothing | A consumer test with the fake download |
| A run on a machine with no image fetches it and runs | **Not verified:** the release is not published, and the repository is private |

**Not verified:** the real fetch (above); x86-64 (no archive), Linux and Windows hosts.

## Consequences

**Positive**
- Once the release exists, a machine with ampoule, libkrun and nothing else runs the golden path; the image's trust is the digest the build already pins.
- The image and the packs share one fetch, one check and one way of keeping nothing from a failure.

**Negative**
- While the repository is private, the fetch fails and the user is told to run `image/build`.
- A new image needs a new release, and the lock's URL names it.

## Alternatives considered

- **A separate store for images, or a fetch step of its own.** Rejected by the owner (ADR 0026: release assets, trusted by the digest).
- **Fetching through the GitHub API with the user's token.** Rejected for now: a token for a private repository is a secret ampoule would need to hold, for a state that ends when the repository is public.
- **Keeping only relative links in the image.** Rejected: busybox's applets are absolute links, and rewriting them would change the image's digest for no gain on the host, where links are never followed.

## Open questions

- None for this piece. The main README's golden path moves to the one line once the release exists ([ADR 0029](0029-the-default-policy.md)).

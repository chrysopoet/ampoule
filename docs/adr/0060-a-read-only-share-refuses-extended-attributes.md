---
number: 0060
title: "A read-only share refuses extended attributes, so an overlay over it stops asking for one per entry"
type: decision
status: Proposed
date: 2026-12-08
amends: [0056]
needs: [0056, 0059]
---
# ADR 0060: A read-only share refuses extended attributes, so an overlay over it stops asking for one per entry

## Context

[ADR 0056](0056-a-world-without-a-copy.md) gives a world its workspace as a read-only share under an overlay, and [ADR 0059](0059-a-read-only-share-is-read-without-open.md) removed the `open` and `release` of each file read. A listing through the overlay stayed slow: `find` over 100,000 entries (1,000 folders of 100 files) took 5.8 s with the guest's caches dropped, against 1.8 s on the bare share and 0.17 s on the host.

The cause was counted in the file server, by the opcode of each request, for the same listing:

| Requests for the listing | Bare share | Through the overlay |
|---|---|---|
| `getxattr` | 0 | 100,742 |
| `readdirplus` | 4,810 | 4,990 |
| `lookup` | 51 | 2,025 |

The overlay asks for the extended attribute `trusted.overlay.origin` of every entry it looks up, and the kernel does not cache the answer, so each entry costs a round trip through the VMM (about 39 µs). The kernel stops asking for a kind of request on a mount once the server refuses it with `ENOSYS`.

## Decision

- **A read-only share refuses `getxattr` with `ENOSYS`.** The kernel then sends no `getxattr` for that share, and a read of an extended attribute of a workspace file in the guest fails as not supported. Nothing the guest needs is lost: the workspace is not written through the share, ampoule keeps no extended attribute there, and a guest reads a file's type and permissions from its status, not from an attribute.
- **`listxattr` is not changed,** and a read-write share, such as the layer, is not changed.
- **The change is a third patch to the pinned libkrun** (`libkrun/read-only-share-without-xattrs.patch`, build `1.19.8-ampoule.3`), with the two before it.

## Consequences

**Positive**
- Measured on the pinned builds before and after (`file-read-noxattr`, five runs each, same machine, spreads do not overlap): `find` over 100,000 entries cold 5,760 → 1,980 ms; open, read and close of 20,000 distinct files cold 167 → 131 µs; the whole script 12.5 → 8.0 s. The warm figures and the repeated open of one file do not change (1,800 ms, 31 µs, 30 µs).

**Negative**
- A guest tool that reads an extended attribute of a workspace file gets "not supported", where before it got the attribute or its absence. Copying a file up on a write works, and is tested.
- A third patch to carry until libkrun has it, and a new build name, so each machine builds libkrun again (`libkrun/build`).

**Still open**
- A listing through the overlay, warm, takes 1.8 s for 100,000 entries, 17 µs for each, against 0.17 s on the host. It is the same on the bare share, so it is the cost of `readdirplus` and not of the overlay. Not examined here.

## Alternatives considered

- **Mount the overlay with options that skip the check.** The check of `trusted.overlay.origin` belongs to the kernel's lookup. No mount option that turns it off was found in the kernel's overlay documentation, and none was tried, so the server is where it is removed.
- **Cache the answer in the guest.** The kernel does not cache an extended attribute, and an agent in the guest cannot change that.
- **Refuse `getxattr` on every share.** The layer is written by the guest, and its attributes belong to the file server's own encoding of the guest's file types ([ADR 0056](0056-a-world-without-a-copy.md)), so it is left as it is.

---
number: 0059
title: "A read-only share is read without open and release: the file server refuses `open`, and reads a file from its inode"
type: decision
status: Proposed
date: 2026-12-08
amends: [0056]
needs: [0056]
---
# ADR 0059: A read-only share is read without open and release: the file server refuses `open`, and reads a file from its inode

## Context

[ADR 0056](0056-a-world-without-a-copy.md) gives a world its workspace as a read-only virtio-fs share, and accepted that small files read about 5.5 times slower in the guest than on the host. The owner asked on 2026-12-08 for the cause and a fix. Measured on the same day, with ledgerbook, on the share through the overlay (median of five runs; specs in `measurements/ampoule/file-read/`):

| Per file, awk in the guest | Guest | Host |
|---|---|---|
| Open, read and close one file, repeated | 133 µs | 17 µs |
| The same on 20,000 distinct files, warm | 142 µs | 21 µs |
| The same, cold | 224 µs | 24 µs |

One large file is not slow: 1 GiB read cold in 270 ms (3.8 GB/s), against 68 ms on the host. The cost is a round trip through the VMM for each request, and a request for each file. A sample of the runner during a read showed its three file-server threads waiting for work in 79% of the samples, so the host's work is not the limit.

libkrun 1.19.8 defines the FUSE "zero message open" feature but no file server implements it, so the guest sends `open` and `release` for every file it reads. It also never answers a lookup of a missing name with a cached miss, so the overlay's upper layer is asked again for a name.

## Decision

- **A read-only share refuses `open` with `ENOSYS`.** The kernel then stops sending `open` and `release` for that share, and sends each `read` with no handle. The refusal is made in libkrun's read-only wrapper, after the flags are checked, so a write is still refused as before.
- **A read without a handle opens the file from its inode** and reads at the offset, with the descriptor shared by readers of one inode as for a read with a handle. No state is kept for the file.
- **The change is a second patch to the pinned libkrun** (`libkrun/read-only-share-without-open.patch`, build `1.19.8-ampoule.2`), as [ADR 0056](0056-a-world-without-a-copy.md) pins the first. It is to go upstream with that one.
- **A read-write share is unchanged.** It still gets a handle for each open file.

## Consequences

**Positive**
- Measured on the pinned builds before and after (`file-read-noopen`, five runs each, same machine, spreads do not overlap): open, read and close of one file 133 → 29 µs; of 20,000 distinct files warm 142 → 31 µs, cold 224 → 167 µs. The same script took 17.9 s and now takes 12.6 s. Reading a large file does not use the removed requests, and its time was not re-measured with the change.
- No change to ampoule's interface, to a policy or to a grant.

**Negative**
- The guest keeps the pages of a file across opens, since no open can invalidate them. A change made on the host to a file is seen when the kernel's cached attributes expire (5 s) and show a new size or time. This is the staleness the share already has for attributes, and ADR 0056 already says the workspace is shared live.
- A read opens the file on the host each time, a system call that a handle saved. The measurement shows the round trip saved is far more.
- A second patch to carry until libkrun has it. The build name changes, so each machine builds libkrun again (`libkrun/build`).

**Not changed by this, and still open**
- `find` over 100,000 entries through the overlay takes 5.8 s cold against 1.8 s on the bare share, and 1.8 s warm against 0.17 s on the host. Neither this change nor the cache of missing names (below) moves it.

## Alternatives considered

- **Answer a lookup of a missing name with a cached miss** (entry with inode 0 and a 5 s timeout). Built and measured in the same run, alone and with this change: no difference in any figure (224 µs stays 224 µs, the listing stays 5.8 s). A cold pass asks each name once, so a cached miss cannot help it. Rejected by measurement, and not shipped.
- **A read-only disk image of the workspace** ([ADR 0038](0038-read-only-grants-as-disks.md)). 100,000 small files read in 360 ms in the guest, but the image is a copy, written on every start, and cannot show a workspace that changes. It stays for grants that never change.
- **A larger read-ahead in the guest.** 128 KB to 1 MB takes a 1 GiB read from 300 to 190 ms and nothing more, and it does not touch the per-file cost.
- **A newer libkrun with the cache policy of its Rust builder.** The defaults already cache names and attributes for 5 s, so a policy changes nothing for a first read, and it means carrying the patches to a newer release.

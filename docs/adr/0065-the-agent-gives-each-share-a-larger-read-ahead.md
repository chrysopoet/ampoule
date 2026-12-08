---
number: 0065
title: "The agent gives each host folder it mounts a read-ahead of 1 MiB"
type: decision
status: Approved
date: 2026-12-08
amends: [0056]
needs: [0004, 0056]
---
# ADR 0065: The agent gives each host folder it mounts a read-ahead of 1 MiB

## Context

The guest's kernel gives a FUSE mount, and so each virtio-fs share, a read-ahead of 128 KiB, and the file server cannot raise it: the kernel takes the smaller of its own value and the server's. Measured on 2026-12-08 with libkrun `1.19.8-ampoule.7` (`file-read-readahead`, groups `*_ampoule7`), one 1 GiB file read once through the share took 290 ms at 128 KiB and 190 ms at 512 KiB, 1 MiB and 4 MiB alike. The value is set in the guest, in `/sys/class/bdi/<device>/read_ahead_kb`, so only the agent, the guest's first process, can set it for every run.

## Decision

- **The agent sets the read-ahead of each virtio-fs folder it mounts to 1 MiB,** right after the mount, through the backing device of the mount. A failure is said on standard error and stops nothing, like a failed mount.
- **Disks are unchanged.**
- **The image changes with the agent:** `e781b385f299`, pinned in `image/lock` with its archive. Built twice to check: without this change the build gives the pinned `6bb1708c8814` again.

## Consequences

**Positive**
- Measured with the images before and after, libkrun `1.19.8-ampoule.7` in both (`file-read-readahead-image`, five runs each, spreads do not overlap): one 1 GiB file read once through the overlay 300 → 190 ms, a 100 MB file 30 → 20 ms. A file read again is unchanged (70 ms), and small files are not read ahead.

**Negative**
- A read of a few bytes of a large file can bring up to 1 MiB of it into the guest's memory.
- The image's archive must be uploaded as the release asset its lock line names before a machine without the image can fetch it; the image before it was not uploaded either.

## Alternatives considered

- **Set it from the host, as a command run before the caller's.** It would be a step of the adapter that a caller could see in its run, and it does not cover a terminal run.
- **A larger value.** 4 MiB measured the same as 1 MiB, and each read brings more into memory.

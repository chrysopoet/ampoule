---
number: 0061
title: "The file server keeps the last files it read open, so a read without a handle does not open the file each time"
type: decision
status: Proposed
date: 2026-12-08
amends: [0059]
needs: [0059]
---
# ADR 0061: The file server keeps the last files it read open, so a read without a handle does not open the file each time

## Context

[ADR 0059](0059-a-read-only-share-is-read-without-open.md) made a read-only share be read without `open` and `release`. A read then has no handle, so the file server opened the file on the host for each read request. The final measurements, taken after the patches of ADR 0059 and [ADR 0060](0060-a-read-only-share-refuses-extended-attributes.md) were merged, found one cost of that: one 1 GiB file read cold through the overlay took 380 ms (`file-read-single`, three runs, 370 to 380), against 270 ms (250 to 300) before ADR 0059. A large file is read in many requests of 128 KB, each of which opened the file again.

## Decision

- **The file server keeps the last 64 files it read without a handle open,** newest first, and reads from the open descriptor. A file that is not among them is opened and put first, and the oldest is closed.
- **A file is dropped from them when the guest's kernel forgets its inode.** A deleted or replaced file is not read from a stale descriptor after that.
- **The number is small on purpose,** so a read of 100,000 files holds 64 descriptors at most, and no setting is added.
- **The change is a fourth patch to the pinned libkrun** (`libkrun/read-only-share-keeps-recent-files.patch`, build `1.19.8-ampoule.4`).

## Consequences

**Positive**
- Measured on the pinned builds before and after (`file-read-recent`, five runs each, same machine): one 1 GiB file read cold through the overlay 370 → 290 ms (350 to 380 and 260 to 300, spreads do not overlap), the figure it had before ADR 0059 within its spread; 100 MB 40 → 30 ms.

**Negative**
- A file read through the share is read from the descriptor opened first, so a file replaced on the host under the same name is a new inode and is read afresh, while one rewritten in place is seen at once, as with a handle. A descriptor of a file deleted on the host stays open, with its bytes, until the guest forgets the inode or 64 other files are read.
- A fourth patch to carry until libkrun has it, and a new build name, so each machine builds libkrun again (`libkrun/build`).

## Alternatives considered

- **Keep every file open until the guest forgets it.** A listing and a read of 100,000 files would hold 100,000 descriptors, past the limit of a process.
- **Keep one descriptor in each inode's record, dropped at once when unused.** That is what a shared descriptor did before, and it is closed as soon as a read ends, so each request opened the file again.
- **Do not refuse `open`.** It would give up the 134 → 30 µs per file that [ADR 0059](0059-a-read-only-share-is-read-without-open.md) measured, to save 110 ms on a gigabyte.

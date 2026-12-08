---
number: 0064
title: "A read-only share refuses flush, so closing a file costs no request"
type: decision
status: Approved
date: 2026-12-08
amends: [0059]
needs: [0059, 0063]
---
# ADR 0064: A read-only share refuses flush, so closing a file costs no request

## Context

After [ADR 0059](0059-a-read-only-share-is-read-without-open.md) a read-only share is read without `open` and `release`, but the guest's kernel still sends `flush` at each `close`. Counted in the file server (2026-12-08), reading 20,000 files once, with the guest's caches dropped, sent about 20,200 `lookup`, 20,100 `read` and 20,000 `flush`. A warm file, whose pages the guest keeps, still cost a `flush` at each close: 31 µs to open, read and close one, against 21 µs on the host. A share nothing writes to has nothing to flush, and the kernel stops sending `flush` on a mount once the server refuses it with `ENOSYS`.

## Decision

- **A read-only share refuses `flush` with `ENOSYS`.** The kernel then sends no `flush` for that share, and `close` succeeds as before.
- **A read-write share is unchanged.**
- **The change is a seventh patch to the pinned libkrun** (`libkrun/read-only-share-without-flush.patch`, build `1.19.8-ampoule.7`).

## Consequences

**Positive**
- Measured on the pinned builds before and after (`file-read-noflush`, five runs each, same machine, spreads do not overlap): open, read and close of one file 29 → 1 µs, of 20,000 distinct files warm 31 → 2 µs, cold 119 → 93 µs; the whole script 4.86 → 3.16 s. A warm file is now read from the guest's page cache with no request at all, faster than the same read on the host (15 to 21 µs). Checked in the guest that every one of the 20,000 reads returned its 64 bytes, before and after.

**Negative**
- A seventh patch to carry until libkrun has it, and a new build name, so each machine builds libkrun again (`libkrun/build`).

**Still open**
- A file read for the first time costs a `lookup` and a `read`, two round trips through the VMM, about 93 µs against 24 µs on the host.

## Alternatives considered

- **Answer `flush` at once with success.** It still costs the round trip it answers.

---
number: 0062
title: "A read-only share reports a file's mode and owner as the host has them, and does not read the override attribute"
type: decision
status: Approved
date: 2026-12-08
amends: [0056]
needs: [0056, 0060]
---
# ADR 0062: A read-only share reports a file's mode and owner as the host has them, and does not read the override attribute

## Context

libkrun's file server keeps the mode and owner a guest gives a file in an extended attribute of the host file, `user.containers.override_stat`, and reads it with every status it reports. After [ADR 0060](0060-a-read-only-share-refuses-extended-attributes.md), `find` over 100,000 entries of the workspace still took 1.98 s with the guest's caches dropped and 1.76 s again straight after, against 0.17 s on the host.

A sample of the runner during that listing (2026-12-08) put 80% of the file server's busy time in `getxattr` of that attribute, read for each entry it lists, and 12% in `lstat`. On macOS, reading an extended attribute that a file does not have costs several times a status.

Nothing a guest does can set the attribute through a read-only share. A workspace file can still carry it: ampoule applies a change with `fs::copy`, which on macOS copies extended attributes, and then sets the guest's mode on the host file.

## Decision

- **A read-only share reports a file's status as the host has it.** The file server does not read `user.containers.override_stat` for a lookup, a listing or a status there. A read-write share, the layer, still reads and writes it.
- **The change is a fifth patch to the pinned libkrun** (`libkrun/read-only-share-without-overrides.patch`, build `1.19.8-ampoule.5`).

## Consequences

**Positive**
- Measured on the pinned builds before and after (`file-read-noovr`, five runs each, same machine, spreads do not overlap): `find` over 100,000 entries cold 1,980 → 720 ms, warm 1,760 → 580 ms; open, read and close of 20,000 distinct files cold 131 → 119 µs; the whole script 7.95 → 5.22 s.

**Negative**
- A workspace file that carries the attribute shows the host's owner and mode in the guest, like every other workspace file, where it showed the owner and mode in the attribute. For a file ampoule applied, the mode is the same, since the apply sets it on the host; the owner is the host's user, where it was the guest's. Tested with a file whose attribute says 755 and owner 0: the guest sees the host's 640 and the host user.
- A fifth patch to carry until libkrun has it, and a new build name, so each machine builds libkrun again (`libkrun/build`).

## Alternatives considered

- **Keep reading the attribute, and cache its absence by inode.** The first listing, the slow one, still reads it for every entry, and the cache must be dropped when a file changes.
- **Stop the apply from copying extended attributes.** Worth doing for its own sake, so the workspace holds no file server's encoding, but it does not remove the read, which a share pays for files with no attribute too.
- **Permission semantics `LinuxSimplified` on the read-only share,** which reads no attribute. It reports every file as the caller's and turns off the caching of attributes; measured on 2026-12-08 at 30.6 s against 21.2 s for 100,000 files (`layer-read-options`, cell `sem1`).

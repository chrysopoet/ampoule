---
number: 0070
title: "A world gives back the memory its guest frees, and its file cache"
type: decision
status: Approved
date: 2026-12-09
amends: [0002]
needs: [0002, 0035, 0056]
---
# ADR 0070: A world gives back the memory its guest frees, and its file cache

Approved by the owner on 2026-12-09 ("fix vm extra ram. i approve any changes and measurements").

## Context

On a Mac the memory of a world comes from the same memory as the model's ([ADR 0002](0002-the-sandbox-mechanism.md)), so every MiB a world holds that its guest does not use is a MiB a model cannot have. [ADR 0002](0002-the-sandbox-mechanism.md) says that free page reporting in libkrun's replace mode gives part of the freed memory back to macOS, and that a long task drops the guest's caches. Neither was built: the runner never set the mode, and nothing in the guest dropped a cache.

libkrun attaches a balloon device, and the guest kernel (libkrunfw 5.6.4: `CONFIG_PAGE_REPORTING`, `CONFIG_VIRTIO_BALLOON`, `CONFIG_COMPACTION`) reports the pages it frees, in whole blocks of 2 MiB. In libkrun's default mode the runner `madvise`s them, which on macOS releases no page the guest has written to: XNU ignores it for memory mapped into a VM. Replace mode, in libkrun since 1.19.8 (`krun_set_balloon_free_page_reporting_mode`), unmaps the reported blocks, maps fresh memory in their place and maps them again, so macOS takes them back. On Linux the default mode gives them back already.

Two things kept the memory even with the mode set:

- **The guest's file cache.** The kernel keeps every file it read or wrote until it needs the memory, and a guest of a few GiB rarely needs it, so the cache grows to the guest's size. The host keeps the same files in its own cache: a file read again after the guest dropped its copy came from there, as fast as the first time (measured below).
- **Free memory scattered over blocks.** The kernel reports only whole 2 MiB blocks that are free.

Measured on 2026-12-09, before this change, with the default policy (2048 MiB): a command that touched 1 GiB and ended left the world at 1144 MiB, and reading one 1 GiB file of the project left it at 2170 MiB, for as long as the world ran. A sandbox session runs a harness for its whole length ([ADR 0034](0034-a-whole-harness-in-the-guest.md)), so a world held what its largest moment touched until the end.

## Decision

- **The runner sets libkrun's free page reporting to replace mode on macOS,** before it configures anything else. A failure is a failed start, like every other call of the runner. On Linux it is not set: the default mode gives the memory back there.
- **The agent watches the guest's memory every 5 seconds** (`ampoule_agent::memory`):
  - When the file cache it could drop, `Cached` less `Shmem` (the files of `/tmp`, which cannot be dropped), is over 128 MiB, it drops it with `drop_caches` 1, file pages only, so the folders and inodes the guest keeps for a share stay ([ADR 0063](0063-a-read-only-share-lets-the-guest-cache-its-folders.md)), then compacts the free memory.
  - When the free memory grew by 64 MiB or more since the last look, it compacts it, so what a program freed becomes whole blocks the kernel reports.
  - A failure is said once on standard error and the watch stops; the guest works as before.
- **The image changes with the agent:** `cf51e94d86ba`, pinned in `image/lock` with its archive. Built twice to the same digest: once to learn it, once to check the pinned archive.
- **What a world holds is read from macOS's `phys_footprint` of the runner,** the figure Activity Monitor and `top` show and the one [ADR 0035](0035-a-vm-run-reports-its-worlds-memory.md) reports as its peak.

## Consequences

Measured on 2026-12-09 on an Apple M5 Pro, macOS 27.2, with the default policy (2048 MiB), through ledgerbook (`vm-memory-return` and `vm-memory-build`; medians, 5 runs for the return cells and 3 for the build cells, all passed; the spreads of the before and after cells do not overlap unless said):

| Measure | Before | Replace mode only | After (this change) |
|---|---|---|---|
| Idle | 117 MiB | 117 MiB | 117 MiB |
| Held after a 1 GiB allocation freed, 45 s at most | 1142 MiB, never returned | 146 MiB, in 13.6 s | 146 MiB, in 13.6 s |
| Held after a 1 GiB file read, 45 s at most | 2169 MiB, never returned | 1171 MiB, never returned | 136 MiB, in 11.6 s |
| Second read of the file | 36 ms | 30 ms | 134 ms (the first read: 141 ms) |
| Peak footprint of a Rust test build (`cargo test --no-run`, 60 s) | 3709 MiB | not measured | 3355 MiB |
| Held 120 s after the build, from 3673 MiB | 3673 MiB | not measured | 576 MiB, not back to idle |
| Build time | 59.5 s | not measured | 56.9 s |

**Positive**
- A world gives back the memory a program frees, and most of its file cache, within seconds. A world that ran one large allocation or read a large file no longer holds that memory for the rest of the session.
- A build's memory comes back in steps. After 120 s it still holds about 460 MiB above idle, against 3.5 GiB before.
- The compaction did not slow the build: 56.9 s against 59.5 s, a small gain whose cause is not known.

**Negative**
- A file the guest reads again after a drop is read from the host's cache through the share, at the speed of a first read: 134 ms against 36 ms for the same second read before.
- The memory comes back in steps of a few hundred MiB every few seconds, so a world needs about 12 s to come back after a program frees memory, and more than 120 s after a build.
- The image's archive must be uploaded as the release asset its lock line names before a machine without the image can fetch it; the images before it were not uploaded either.

## Alternatives considered

- **Set the mode and nothing else.** Measured: it gives back what a program freed, but not the file cache, which a build or a read of large files fills to the guest's size.
- **Drop the cache after each command, from the host.** A sandbox session that runs a harness is one command for its whole length, so the cache would grow until it ends; and it would be a step of the caller's run.
- **Drop the cache and the folders and inodes too (`drop_caches` 3).** The guest would list a share's folders from the host again, the cost [ADR 0063](0063-a-read-only-share-lets-the-guest-cache-its-folders.md) removed.
- **Limit the cache with a cgroup's `memory.high`.** It reclaims a program's own memory too, and slows it when it needs more.
- **virtio-fs DAX, so the guest maps the host's cache and keeps no copy.** [ADR 0056](0056-a-world-without-a-copy.md) found DAX active and no faster; what it saves in memory, and what it costs a share that is written, were not measured. It stays open.
- **A smaller default memory for the guest.** The size is a ceiling, not a reservation: a page the guest never touches costs the host nothing. With the memory given back, a smaller ceiling saves little and makes a large build fail.

## Open questions

- **The footprint above the guest's ceiling.** During a build the runner's `phys_footprint` peaks at about 3.35 GiB with this change, and 3.7 GiB without, against a guest ceiling of 2048 MiB. About 1.3 GiB of that is not the guest's own memory. It is not explained by this change, and it is not known whether it comes from the host's share, the runner, or libkrun's replace mode. It may change the design.
- **Linux.** Whether a Linux host gives the memory back with the default mode is said by libkrun's documentation and was not measured.

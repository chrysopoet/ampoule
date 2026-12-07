---
number: 0057
title: "The guest forgets its cache of the copy before the next command after a change on the host"
type: piece
status: Approved
date: 2026-12-07
amends: [0053]
needs: [0053]
---
# ADR 0057: The guest forgets its cache of the copy before the next command after a change on the host

Approved by the owner on 2026-12-07, who chose this option among the three below.

## Context

[ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) lets a caller revert paths of a copy while a guest has it open, and a fork's refresh takes its parent's changes into the copy between commands. Both change the copy on the host. ADR 0053 asked whether libkrun's virtio-fs serves the guest a stale file after such a change, and decided that if it does, the share's cache is turned off.

Measured on this Mac with libkrun 1.19.8, from a guest that had read a file before the host changed it:

| Change on the host | What the guest reads next |
|---|---|
| The file replaced by a rename (written beside, renamed in) | "No such file" for about 3 seconds, then the new file |
| The file written in place, larger than before | The new content cut to the old size |
| A new file the guest had looked for and not found, a removed file, a new folder | The change, at once |
| Any of these, after the guest drops its caches (`echo 3 > /proc/sys/vm/drop_caches`) | The change, at once |

**The share's cache cannot be turned off.** libkrun's C API adds a share with a tag, a path, a DAX window, read-only and permission semantics (`krun_add_virtiofs` to `krun_add_virtiofs4`); it takes no cache policy. So ADR 0053's fallback cannot be built with libkrun as it is.

## Decision

- **A guest forgets its cache of the copy before the next command after a change on the host.** A copy's `Changes` handle notes that it changed when a revert reverted something or a refresh took something in. Before the session runs its next command, it runs, in the guest, `sync && echo 3 > /proc/sys/vm/drop_caches`: the kernel writes what is dirty, then drops its page cache, entries and inodes, so the next read asks the host. The step is not a command of the session, and is not in the receipt.
- **A guest that cannot forget ends the session,** with `workspace_failed`, so no command reads a stale copy.
- **A command that runs while the host changes the copy may read the old state until it ends.** ADR 0053 said a revert "is seen in the guest at its next read"; it is seen by the next command.
- **A revert and a refresh write a file that is there already in place,** keeping its inode, so a command that runs meanwhile does not find the file missing for seconds. A program reading the file at that moment may see a part of the write, as ADR 0053 already says a revert changes a file under a running program.

### Criteria

| Criterion | How it is checked |
|---|---|
| A guest that read a file reads the host's revert of it at its next command | A real-VM test |
| A fork's guest that read a file reads its parent's version at its next command after a refresh | A real-VM test with two guests |
| The guest forgets once after a change, and not again without one | A consumer test with the fake machine |
| What forgetting costs a command that reads a toolchain pack | ledgerbook, measurement `sandbox-forget`; reported, not a limit |

Checked on 2026-12-07: the three tests pass. `sandbox-forget`, batch `20261206T235105-3e58`, a `vm session` reading the whole Rust pack twice, 10 runs each, shuffled: 395 ms (365–408) with the cache kept, 506 ms (464–529) with it forgotten in between, 111 ms more, the spreads apart. It is paid only by the first command after a change.

## Consequences

**Positive**
- A revert, and another agent's published work, are what the next command reads, on libkrun as it is.
- Nothing changes in libkrun, the image or the agent: the step uses the image's `sh` and the kernel.

**Negative**
- The first command after a change pays to read again what it reads: about 0.1 s for the Rust pack.
- A command running during a revert may read the old state.
- The step depends on the image's `sh` and `/proc`, which the base image has.

## Alternatives considered

- **The guest agent writes the changes,** sent over the wire, through the guest's own file system, so they are coherent at once, even during a command. More protocol, the files' bytes over vsock, and a new image. Not chosen.
- **A cache-policy option contributed to libkrun,** and a workspace share with no cache. Coherent always, but every read goes to the host, and it waits for an upstream release and the Homebrew formula. Not chosen.
- **Wait out the guest's cache** before the next command. About 3 seconds after each change, and the size of a file written in place stays wrong until its attributes expire. Rejected.

## Open questions

- None for this piece.

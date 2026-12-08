---
number: 0013
title: "A workspace's snapshots are read by several threads"
type: piece
status: Approved
date: 2026-12-05
amends: []
needs: [0003, 0011]
---
# ADR 0013: A workspace's snapshots are read by several threads

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0011](0011-the-command-sandbox-against-its-criteria.md) measured `ampoule sandbox run -- true` at 2.30 s with a workspace of 26,020 files (483 MB), against 258 ms with one file, and left open where the time goes. The workspace adapter takes three snapshots of the tree (the source and the copy when the copy is made, the copy again for the changes) and removes the copy at the end, each by one thread.

Measured with ledgerbook (workspace `ampoule`, measurement `workspace-phases`, a measurement program in `ampoule-clone`'s examples, 10 runs each), for the 26,020-file tree:

| Phase | One thread | One thread per processor |
|---|---|---|
| The copy (`clonefile` and two snapshots) | 692 ms (687–781) | 425 ms (413–432) |
| The changes (one snapshot) | 201 ms (199–204) | 97 ms (96–99) |
| The removal | 1,067 ms (1,058–1,085) | 1,084 ms (1,063–1,103) |

The removal is no quicker with several threads: on APFS, removing files from one tree from several threads at once gains nothing.

## Decision

- **A snapshot is read by one thread per processor,** sixteen at most. The threads share a queue of folders: each takes a folder, reads its entries and their metadata, and puts its subfolders back, so a deep tree and a wide one are both shared. The first error stops the walk and is returned. The snapshot it gives is the same as before.
- **The removal stays one thread** (the standard library's), since several gained nothing.
- **`ampoule-clone` has a measurement program,** `examples/workspace.rs`, which prints the phases of one workspace as a ledgerbook run.

### Measured

`ampoule sandbox run -- true` with the 26,020-file workspace (measurement `sandbox-cost`, group `true-large`, 20 runs): 2,297 ms median before, 1,875 ms (1,851–1,967) after. A small workspace is unchanged within the noise.

## Consequences

**Positive**
- A run with a large workspace costs about 400 ms less, and reading its changes takes half the time.

**Negative**
- The removal of a large copy still costs about a second at the end of each run.
- The adapter starts threads for each snapshot, which costs more than it saves for a tree of a few files (a millisecond or less, within the noise of the measurement).

## Alternatives considered

- **Removing the copy from several threads.** Measured: no gain. Rejected.
- **Skipping the copy's first snapshot,** by taking the time of the copy as every entry's change time. It would save one walk, but changes the rule of the changeset in the core, which compares change times for equality. Rejected for now.

## Open questions

- **The removal of a large copy:** moving it aside at once and removing it in the background, with what is left behind removed at the next run, would take the second off a run. It needs a process that outlives the command, or leaves the removal to the next run; decided when a caller needs it.

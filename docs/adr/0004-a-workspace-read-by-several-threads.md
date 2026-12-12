---
number: 0004
title: "A workspace's snapshots are read by several threads"
type: piece
status: Approved
date: 2026-12-05
amends: []
needs: [0001, 0003]
---
# ADR 0004: A workspace's snapshots are read by several threads

## Context

[ADR 0003](0003-the-command-sandbox-against-its-criteria.md) measured a run with a large workspace as much slower than one with a small workspace, and left open where the time goes. The workspace adapter takes three snapshots of the tree (the source and the copy when the copy is made, the copy again for the changes) and removes the copy at the end, each by one thread.

The phases of one workspace were measured with ledgerbook; the figures are in [the evidence](../evidence/0004-a-workspace-read-by-several-threads.md).

The removal is no quicker with several threads: on APFS, removing files from one tree from several threads at once gains nothing.

## Decision

- **A snapshot is read by one thread per processor,** sixteen at most. The threads share a queue of folders: each takes a folder, reads its entries and their metadata, and puts its subfolders back, so a deep tree and a wide one are both shared. The first error stops the walk and is returned. The snapshot it gives is the same as before.
- **The removal stays one thread** (the standard library's), since several gained nothing.
- **`ampoule-clone` has a measurement program,** `examples/workspace.rs`, which prints the phases of one workspace as a ledgerbook run.

The run's figures, before and after, are in [the evidence](../evidence/0004-a-workspace-read-by-several-threads.md).

## Consequences

**Positive**
- A run with a large workspace costs less, and reading its changes takes less time.

**Negative**
- The removal of a large copy still costs time at the end of each run.
- The adapter starts threads for each snapshot, which costs more than it saves for a tree of a few files (within the noise of the measurement).

## Alternatives considered

- **Removing the copy from several threads.** Measured: no gain. Rejected.
- **Skipping the copy's first snapshot,** by taking the time of the copy as every entry's change time. It would save one walk, but changes the rule of the changeset in the core, which compares change times for equality. Rejected for now.

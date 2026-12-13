+++
id = "3yj8"
title = "A workspace's snapshots are read by several threads"
date = 2026-12-05
needs = ["cz6e", "k5dm"]
amends = []
supersedes = []

[[claims]]
id = "c1"
text = "A workspace's folders are read by threads, and every file is found once"
check = "test crates/ampoule-walk/src/lib.rs::every_file_and_folder_of_a_deep_and_wide_tree_is_found_once"
+++
# ADR 3yj8: A workspace's snapshots are read by several threads

## Context

[ADR k5dm](../6-quality/k5dm-the-command-sandbox-against-its-criteria.md) measured a run with a large workspace as much slower than one with a small workspace, and left open where the time goes. The workspace adapter takes three snapshots of the tree (the source and the copy when the copy is made, the copy again for the changes) and removes the copy at the end, each by one thread.

The phases of one workspace were measured with ledgerbook; the figures are in [the evidence](../../evidence/2026-12-05-3yj8-a-workspace-read-by-several-threads.toml).

The removal is no quicker with several threads: on APFS, removing files from one tree from several threads at once gains nothing.

## Decision

- **A snapshot is read by one thread per processor,** sixteen at most. The threads share a queue of folders: each takes a folder, reads its entries and their metadata, and puts its subfolders back, so a deep tree and a wide one are both shared. The first error stops the walk and is returned. The snapshot it gives is the same as before.
- **The removal stays one thread** (the standard library's), since several gained nothing.
- **`ampoule-clone` has a measurement program,** `examples/workspace.rs`, which prints the phases of one workspace as a ledgerbook run.

The run's figures, before and after, are in [the evidence](../../evidence/2026-12-05-3yj8-a-workspace-read-by-several-threads.toml).

## Consequences

**Positive**
- A run with a large workspace costs less, and reading its changes takes less time.

**Negative**
- The removal of a large copy still costs time at the end of each run.
- The adapter starts threads for each snapshot, which costs more than it saves for a tree of a few files (within the noise of the measurement).

## Alternatives considered

- **Removing the copy from several threads.** Measured: no gain. Rejected.
- **Skipping the copy's first snapshot,** by taking the time of the copy as every entry's change time. It would save one walk, but changes the rule of the changeset in the core, which compares change times for equality. Rejected for now.

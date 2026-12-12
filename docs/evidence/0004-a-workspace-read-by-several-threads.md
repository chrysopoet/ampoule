# Evidence for ADR 0004: a workspace's snapshots are read by several threads

The decision is in [ADR 0004](../adr/0004-a-workspace-read-by-several-threads.md). [ADR 0003](../adr/0003-the-command-sandbox-against-its-criteria.md)'s evidence shows that a run with a 26,020-file workspace costs 2.30 s, against 258 ms with one file.

## 2026-12-05: The phases of one workspace

Measured with ledgerbook (workspace `ampoule`, measurement `workspace-phases`, the measurement program in `ampoule-clone`'s examples, 10 runs each), for the 26,020-file tree. Ranges are the spread of the runs.

| Phase | One thread | One thread per processor |
|---|---|---|
| The copy (`clonefile` and two snapshots) | 692 ms (687 to 781) | 425 ms (413 to 432) |
| The changes (one snapshot) | 201 ms (199 to 204) | 97 ms (96 to 99) |
| The removal | 1,067 ms (1,058 to 1,085) | 1,084 ms (1,063 to 1,103) |

The removal gains nothing from several threads.

## 2026-12-05: The whole run

`sandbox run -- true` with the 26,020-file workspace (measurement `sandbox-cost`, group `true-large`, 20 runs): 2,297 ms median before, 1,875 ms (1,851 to 1,967) after. A small workspace is unchanged within the noise.

The adapter's threads cost more than they save for a tree of a few files; the cost is within the noise of the measurement.

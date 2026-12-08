---
number: 0058
title: "A kept copy is read alone: the store lists only its own kind, and one copy is described without the others"
type: decision
status: Proposed
date: 2026-12-08
amends: [0046]
needs: [0046, 0055, 0056]
---
# ADR 0058: A kept copy is read alone: the store lists only its own kind, and one copy is described without the others

## Context

A caller that opens a session on a kept copy used to wait for ampoule to read the state of every folder in the store. Measured on 2026-12-08, a thread's second message waited about 10 s before its first model step (10.7 s a run, spread 0.25 s, against 1.1 s once the folder named below was set aside).

- `KeptCopies::list` read `state.json` of every folder in the store and kept those that parsed as its kind. The disk copies of [ADR 0046](0046-a-kept-copy-applied-and-reverted-many-times.md) and the layers of [ADR 0056](0056-a-world-without-a-copy.md) share one folder, so each adapter read the other's state, which holds a path-by-path record of the project. One was 1.98 GB.
- `Sandbox::open_kept` listed the whole store to find one id, and a caller that checked an id first listed it once more.

## Decision

- **A store lists only its own kind of copy.** A folder is looked at only when it has what its kind needs: a layer has `layer/upper`, a disk copy has `root`. Another folder's state is never read.
- **`KeptCopies::info(id)` describes one copy.** It gives the copy's source and time, and reads no other folder. It is refused with `kept_copy_unknown` for an id the store does not have as its own kind, or whose state is missing or unreadable, as `list` leaves such a folder out.
- **`open_kept` and `ampoule kept show`, `apply` and `delete` use `info`,** not `list`, to find the copy.

## Consequences

- With the old disk copies still in the store, `ampoule kept list` took a median of 3.6 s and takes 19 ms (10 runs each, ledgerbook measurement `ampoule-kept-list`).
- `KeptCopies` has a method more. An adapter outside this repository implements it, or does not build.
- A copy's state that grows with its changes is still read in full when that copy is listed or described. Reading less of it is not decided here.

## Alternatives considered

- **Delete the old disk copies only.** It fixes one machine and leaves the next store with a folder of the other kind, or a large layer, as slow.
- **Read less of each state in `list`** (only its source and time). It does not remove the cost of folders that are not the store's kind, and it is a second change to a file's reading, kept for when a layer's own state is measured to be slow.
- **A separate store folder for each kind.** It moves the files of existing users, and backwards compatibility is not a requirement only until the product is public, so it is better decided with the layout of the data folder.

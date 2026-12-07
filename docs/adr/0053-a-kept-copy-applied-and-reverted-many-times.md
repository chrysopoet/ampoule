---
number: 0053
title: "A kept copy: its changes listed, applied and reverted many times, and forks that several agents share without overwriting each other"
type: piece
status: Approved
date: 2026-12-06
amends: [0005, 0019, 0024, 0025]
needs: [0005, 0016, 0019, 0024, 0025, 0052]
---
# ADR 0053: A kept copy: its changes listed, applied and reverted many times, and forks that several agents share without overwriting each other

## Context

A sandbox session ([ADR 0024](0024-the-sandbox-session.md)) runs commands in one copy of the caller's folder and ends with one changeset. The caller applies it, all or part, or discards the whole copy. Then the copy is gone.

An agent that works for a long time with a person watching needs more. The person reads what the agent changed while it works, takes some of it into the real folder, drops some of it, and lets the agent go on, many times over the same copy. The agent works across several sandbox sessions (one per message, say) and should see its earlier changes, applied or not. And the person may look at the changes after the program that ran the session has stopped.

Several agents may also work on one project at once and should see each other's work. Two guests that write one folder can overwrite each other's files: any program an agent runs writes, and only the file system could refuse a stale write. Each guest's file system is libkrun's virtio-fs server in its runner, which ampoule loads and does not own.

What ampoule has today, read from the code on 2026-12-06:

| Need | Today |
|---|---|
| Apply again after an apply | Yes: `DiskWorkspace::apply` moves its starting point, so the next apply sends only what is new. Only on a `Run`, after the session ended |
| Apply while a command runs | No: the workspace is inside the `Session`, which is not `Send`, and `exec` holds it |
| Drop the changes to some paths and keep the others | No: `Workspace::discard` removes the whole copy |
| A copy that outlives the program, opened again | No: the copy is a temporary folder removed when the `Run` is dropped |
| Another session on the same copy | No: `Sandbox::open` always clones the source |
| Several agents on one project, without overwriting each other | No |

**A defect, latent today, found while reading.** After an apply, `DiskWorkspace` takes a new snapshot of the whole copy and of the whole caller's folder as its starting point. Nothing writes while a `Run` is applied, so nothing is lost now. With an apply during a command, a file the command writes between the apply's listing and that snapshot leaves the changeset without being applied; and a file the user changes in the caller's folder at that moment is taken as the starting point, so a later apply overwrites it without `workspace_changed`.

## Decision

**A copy can be kept on disk under an id. While it is open, from a sandbox session running on it or on its own, a caller lists its changes, applies some, and reverts some, as often as it wants. Each apply or revert moves the starting point of the paths it touched only. Several agents share a kept copy through forks: each writes only its own fork, publishes to the shared copy after each command, and takes the others' work before each command, so no agent's write ever lands on another's.**

### Terms

- **Kept copy:** a clone of the caller's folder with its starting points, kept on disk under an id after a sandbox session, so later sessions run on it and its changes are applied or reverted many times. Added to the glossary with this ADR.
- **Revert** a path: the copy's path takes the caller's folder's present version (a file, a link, a directory, or nothing), and its change leaves the changeset. **Discard** stays the removal of a whole copy.
- **Fork:** a kept copy cloned from another kept copy, its **parent**, which is its source: applying the fork writes to the parent, not to the caller's folder.
- **Publish** and **refresh:** after a command, a fork's changes are applied to its parent; before one, the parent's changes that the fork did not make are taken into it.

### The library

| Item | What it does |
|---|---|
| `Changes` | A handle to one copy's changes, `Send + Sync`, cloned freely. From a `Session` (`Session::changes`) or from a kept copy opened alone. |
| `Changes::list` | The changeset now, with each listed path's change time in the copy: a `Pending`. About 0.1 s on the large bench workspace, as one snapshot is ([ADR 0016](0016-a-workspace-read-by-several-threads.md)). |
| `Changes::apply(&Pending)` | Writes the listed paths, or those the caller kept of them, to the caller's folder. |
| `Changes::revert(&Pending)` | Puts the caller's version back in the copy for the listed paths, or those the caller kept. |
| `Run::keep` | After `finish`, keeps the copy and returns its `KeptId` in place of removing it. |
| `Sandbox::open_kept(KeptId, Request)` | Opens a sandbox session on a kept copy instead of a new clone. The request's source must be the copy's source, or it is `policy_invalid`. |
| `Changes::refresh` | Takes into the copy every path its source changed since the copy's starting point, where the copy did not change it; returns those taken and the conflicts, paths changed on both sides, which it leaves. |
| `Changes::publish` | Applies all the copy's changes to its source, or none: a conflict refuses the whole publish, and returns the conflicts. |
| `KeptCopies` | The store of kept copies: `list` (id, source or parent, made, pending count, forks), `open` (a `Changes` without a guest), `fork`, `discard`. Under `~/.chrysopoet/ampoule/kept/<id>/`, as every location comes from `ampoule-data`. |

`Workspace` gains `Send`, and its starting points sit behind a lock, so a caller's thread lists, applies and reverts while another thread waits in `exec`.

### Apply what was reviewed, and nothing else

- **The paths are applied as listed.** For each path, its change time in the copy must still be the one in the `Pending`. Otherwise the whole apply is refused with a new code, `change_moved`, and the path; the caller lists again. A program still writing the file cannot get a half-written file, or one newer than the reviewed one, into the caller's folder.
- **All or nothing.** Every file is first written beside its place, then the change times are checked again, then every file is renamed in. A failure before the renames writes nothing to the caller's folder. `workspace_changed` is checked as now ([ADR 0005](0005-the-command-sandbox.md)), with directories as [ADR 0052](0052-directories-in-the-changeset.md) says.
- **The starting point moves per path.** After an apply or a revert, the starting points of the copy and of the caller's folder change for the touched paths only, never by a new snapshot of the whole tree. This fixes the defect above.

### Several agents: synced forks

- **One running sandbox session per kept copy.** A second session on a copy that has one is refused with `kept_copy_busy`. Agents that work at once each get a fork of the shared copy.
- **A fork is a clone of its parent,** made as a first copy is: by `clonefile` or reflink where the file system has it, about 0.4 s for the large bench workspace ([ADR 0016](0016-a-workspace-read-by-several-threads.md)). A fork may be forked.
- **A session opened on a fork with sync on** refreshes the fork before each command and publishes it after each command. A command's changes reach the parent whole or not at all, so the shared copy never holds half of one command's work.
- **A conflict is never written over.** When another agent published a path this fork also changed, the publish is refused, the changes stay in the fork, and the command's outcome names the conflicting paths. The agent, or the person, settles it: a revert of the path takes the parent's version, and the next publish carries the rest.
- **Agents see each other's work at command boundaries,** not during a command: a command runs on its own fork, unchanged by others while it runs.
- **Who published what is kept.** The parent's state records, for each published path, the fork, the session and the command; the session's receipt lists what each command published and what conflicted.
- **This holds for any program,** because no guest writes another guest's folder. No virtio-fs change is needed.

### Revert

- **The caller's present version wins.** A reverted path in the copy becomes what the caller's folder holds now, whatever it held when the copy was made, so a revert never needs `workspace_changed`. It also settles a path that both sides changed.
- **A running program sees it.** A revert while a command runs changes a file under it; the program's next write is a new change. The caller decides when to revert.
- **A revert is seen in the guest at its next read.** The copy reaches the guest through virtio-fs. Whether libkrun's virtio-fs serves a stale file after a change on the host is checked by a real-VM test (Criteria); if it does, the share's cache is turned off for the workspace, and the cost is measured.

### Kept on disk

- **Its state is written beside the copy,** with the source path, the starting points, the ignore files as they were when the copy was made ([ADR 0025](0025-ignored-paths-out-of-the-review.md)), and when it was made. Written beside and renamed in after each apply or revert.
- **An interrupted apply is finished at the next open.** Before the renames, the apply writes the paths it is about to move; after them, it records the new starting points and clears that note. A kept copy opened with a note re-reads those paths, so a crash between the two cannot make an applied path look unapplied.
- **Any number of processes may open a kept copy.** Each operation that writes its state (apply, revert, refresh, publish, fork) holds an exclusive lock on it while it runs, and a listing a shared one. The system drops a lock when a process dies, so nothing is held between operations.
- **A running session leaves a lease** with its process id and start time. A kept copy with a live lease, or with forks, cannot be discarded: a new code, `kept_copy_busy`. A lease whose process is gone is removed when it is found.
- **An unknown id** is a new code, `kept_copy_unknown`.
- **Nothing removes a kept copy but `discard`.** On a file system that clones, it costs the files changed in it; where ampoule copies, the whole folder.

### The receipt

- **A session's receipt says what was applied and reverted during it,** with each path's change time, beside the changeset left at `finish`. Its signed header moves to the next version ([ADR 0019](0019-signed-receipts.md)).

### The command

The command is an adapter of the library: `ampoule vm session --keep` keeps the copy and prints its id, `ampoule vm session --kept ID` opens on one, and `ampoule kept list`, `show ID`, `apply ID [PATH...]`, `revert ID [PATH...]` and `discard ID` work on kept copies. `apply` and `revert` without paths take every listed change, after a confirmation on a terminal or `--yes`, as destroying data needs.

### Criteria

| Criterion | How it is checked |
|---|---|
| Apply, revert, apply again on one copy: the caller's folder ends as the world's paths that were applied, and nothing else | Workspace contract tests, against the fake and `ampoule-clone` |
| A file written during an apply is either applied as listed or refused with `change_moved`, and is still in the next listing | A contract test with a writer thread, many rounds |
| A file the user changes in the caller's folder during an apply is never overwritten later without `workspace_changed` | The same, on the caller's side |
| Apply and revert from another thread while `exec` waits | A consumer test, with the fake machine; a real-VM test |
| A revert is seen by the guest's next read | A real-VM test |
| A kept copy survives the process: kept, opened by another process, a session on it sees earlier changes, applied and discarded | A consumer test across two processes |
| A crash between the renames and the state is finished at the next open | A fault-injection test that stops the apply there |
| Two processes list, apply and revert one kept copy at once, many rounds: the state stays whole | A consumer test across processes |
| A second session on a copy, and a discard with a live session or a fork, are refused with `kept_copy_busy`; a dead session's lease does not block | Consumer tests |
| Two agents on two forks, many rounds, changing the same and different files: no write of one is ever lost to the other; each conflict is refused and named; each agent sees the other's published work at its next command | A contract test with the fake machine; a real-VM test with two guests |
| A command's changes reach the parent whole or not at all | A fault-injection test that stops a publish halfway |
| Fork, refresh and publish on the large bench workspace | Recorded with ledgerbook, measurement `sandbox-review`; reported, not a limit |
| `Changes::list` on the large bench workspace | Recorded with ledgerbook, measurement `sandbox-review`; reported, not a limit |

Checked on 2026-12-07: the workspace contract's six new cases and the kept-copy contract's seven pass against `ampoule-clone` (clone and copy); the two forks over 60 rounds agree with the model after every publish, with conflicts and publishes both exercised; an apply cut short after its journal is finished at the next open; two processes apply and revert one kept copy at once and its state stays whole; a lease held by a killed process is freed; on a real guest, an apply and a revert from another thread while a command runs, and two guests on two forks sharing work with a conflict refused. A copy listed while a program writes it found an entry gone between the read of its folder and its own, and failed: the walk now skips what a program removed meanwhile. The cache question is answered by [ADR 0057](0057-the-guest-forgets-its-cache-after-a-host-change.md): the share's cache cannot be turned off, and the guest forgets its cache before the next command after a change. Sync is refused on a kept copy that is not a fork (`policy_invalid`), which would publish into the caller's folder. On the large bench workspace (26,020 files), ledgerbook `sandbox-kept`, batch `20261206T235332-9acf`, 10 runs each: `ampoule kept show` (a process, the state read, one listing) 345 ms (342–356); `ampoule kept fork` with the fork's discard 2,032 ms (2,013–2,049). A publish is two listings and the writes, and is not measured on its own.

## Consequences

**Positive**
- A person can take an agent's work into the real folder piece by piece while it works, and drop what is wrong without stopping it.
- An agent's work survives the program that started it, and goes on in the next sandbox session with its earlier changes.
- The latent loss of changes on apply is fixed before it can happen.
- Several agents work on one project at once, see each other's work, and never overwrite it, whatever programs they run.

**Negative**
- Kept copies stay until discarded: a caller that forgets them leaves disk behind. `ampoule kept list` shows them.
- A revert changes a file under a running program.
- Three new error codes, and the changeset's starting points become state on disk with a format to keep.
- If virtio-fs caches the workspace, turning its cache off makes file access in the guest slower.
- A synced command costs a refresh and a publish: two snapshots, milliseconds on a small project and some tenths of a second on the large bench workspace.
- An agent sees another's work only between its own commands.

## Alternatives considered

- **A revert back to the copy's first version,** not the caller's present one. It needs every file's first version kept: a second clone at every start, and its cost on every run. Rejected.
- **A new snapshot of the whole tree after each apply,** as now. Loses changes made during the apply. Rejected.
- **A daemon that holds copies between programs.** Rejected before (plan 8.2): a long-lived process to manage, where a folder and a lock do the same.
- **Changes as git commits in the copy, taken by patch or merge** (plan step 13). Works only for a project in git, and a merge is a decision ampoule leaves to the person. Kept for its own step.
- **Only whole discard, with re-cloning.** Throws away the agent's other work. Rejected.
- **Several sessions writing one copy.** Agents see each other's writes at once, but one can overwrite another's file. Rejected by the owner.
- **A virtio-fs server of ampoule's that refuses a stale write,** so a shared folder is safe. It means forking libkrun or writing a file system server, for one feature. Rejected.
- **A publish of the paths without conflict, leaving the rest.** The shared copy could hold half of a command's work, such as a renamed function without its callers. Rejected.
- **Locks a program takes on a file.** Most programs take none. Rejected.

## Open questions

- **Whether libkrun's virtio-fs caches the workspace** against changes on the host, and what turning it off costs. Answered by the real-VM test above.

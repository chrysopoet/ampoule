---
number: 0052
title: "Directories are entries of the changeset: an empty one is added, and a removed one is removed"
type: piece
status: Approved
date: 2026-12-06
amends: [0005, 0025]
needs: [0005, 0025]
---
# ADR 0052: Directories are entries of the changeset: an empty one is added, and a removed one is removed

## Context

A changeset lists files and links only ([ADR 0005](0005-the-command-sandbox.md)). `Kind` says so: "Directories are not entries: a directory exists while a file in it does, and an empty one is not tracked" (`ampoule-sandbox/src/changeset.rs`). The snapshot walks directories and does not record them, and an apply makes a file's parent folders as it writes the file.

So what the caller's folder becomes after an apply is not what the world held. Read from the code on 2026-12-06:

| In the world | In the changeset | In the caller's folder after an apply |
|---|---|---|
| `mkdir build` | nothing | no `build` |
| `rm -r old` (with files) | the files, deleted | an empty `old`, and the empty folders below it |
| `mv src/a src/b` | the files of `a` deleted, those of `b` added | `src/b` with the files, and an empty `src/a` |
| `mkdir -p a/b && touch a/b/f` | `a/b/f` added | `a/b/f`: right, by accident |

A reviewed changeset is meant to be the whole of what leaves the world. A folder the program made or removed is part of it: a build expects its empty output folder, and a removed module that leaves its folder behind is a different project.

### Field check (2026-12-06, from documentation known to the author; not searched on the web)

| Tool | Directories |
|---|---|
| git | Not tracked: an empty folder cannot be committed, which is why projects keep `.gitkeep` files |
| `docker diff` | Lists folders as entries, `A`, `C` or `D`; a folder is `C` whenever an entry in it changed, so most lines are folders |
| overlayfs | A removed folder is a whiteout, a replaced one is opaque; the folder is an entry of the upper layer |
| rsync `--delete` | Makes and removes folders to match the source, empty ones included |

ampoule takes rsync's result (the folder matches the world, empty folders included) and avoids `docker diff`'s noise (a folder is not changed because something inside it changed).

## Decision

- **A directory is an entry.** `Kind` gains `Directory`. The snapshot records every directory below the copy's root, the root itself not included, so an empty folder is in it.
- **A directory is added or deleted, never changed.** Its change time moves whenever an entry in it is added or removed, so comparing it would list every parent of every change. Two snapshots compare a directory by being there and by its kind only. A path that was a directory and became a file or a link, or the other way, is changed, as a file that changes kind is now.
- **The changeset says what each path is.** Each of `added`, `changed` and `deleted` lists `Change { path, kind }`, where `kind` is the kind after the change for `added` and `changed`, and before it for `deleted`. Its JSON gives `{"path", "kind"}` with `kind` one of `file`, `symlink`, `directory`. A tool that shows a review, a receipt and the `--json` outputs read it from there; no path is given a trailing `/`.
- **Every directory is listed,** not only empty ones: `mkdir -p a/b && touch a/b/f` adds `a`, `a/b` and `a/b/f`. A reviewer who leaves out `a/b` and keeps `a/b/f` gets `a/b` anyway, as an apply makes a written file's parents; the folder is not refused for it.
- **An apply makes and removes folders.** Added directories are made with the copy's permissions, parents first. Deleted entries are removed children first, and a directory only with `rmdir`, never recursively.
- **An apply never removes what the copy did not see.** Before writing anything, a deleted directory is checked: in the caller's folder it must hold nothing but entries this apply deletes. Anything else there, such as a file the user made meanwhile, refuses the whole apply with `workspace_changed` and that path, as a changed file does today ([ADR 0005](0005-the-command-sandbox.md)).
- **Ignored folders follow the ignore rules** ([ADR 0025](0025-ignored-paths-out-of-the-review.md)). A rule written for directories, such as `target/`, now sees the kind of the entry, as git's does. A directory of `Run::ignored` is applied only when `review` names it, as a file is.
- **The receipt's changeset carries the kind;** its signed header moves to the next version, as every change of the receipt's shape does.
- **The permissions of a directory are not tracked** after it is made: a `chmod` of a folder does not change the changeset. A file's are, through its change time, as now.

### Criteria

| Criterion | How it is checked |
|---|---|
| The four rows of the table above give, after an apply, a caller's folder that matches the world | Workspace contract tests, against the fake and `ampoule-clone` |
| A directory is never listed as changed because an entry in it changed | A unit test of `Changeset::between`, and the property test of the changeset |
| A deleted directory that holds a file the copy did not see refuses the apply, and nothing is written | A workspace contract test |
| `target/`-style rules ignore a directory and not a file of that name | The gitignore matcher's test against git |
| The JSON of a changeset, the receipt and the schema agree | The schema snapshot and the receipt tests |
| The snapshot's cost on the large bench workspace (26,020 files) | Recorded with ledgerbook, measurement `sandbox-cost`, before and after; reported, not a limit |

Checked on 2026-12-07: the workspace contract's four new cases pass against `ampoule-clone` (clone and copy), the property tests of the changeset pass (2,048 fixed cases each), and on a real guest `mkdir`, `rm -r`, `mv` of a folder and `mkdir -p` are applied as the guest left them. `vm run -- true`, ledgerbook measurement `sandbox-cost`, batch `20261206T231233-d9c7`, 15 runs each, shuffled: the large workspace (26,020 files, 4,492 directories) 1,977 ms (1,934–2,012) against 1,941 ms (1,918–1,977) before, the tree 238 ms against 233 ms; both within the noise.

## Consequences

**Positive**
- After an apply, the caller's folder is what the world held: empty folders made, removed folders gone, renames without leftovers.
- A review shows the folders a program made or removed.

**Negative**
- A changeset is longer: each new folder is a line. A review tool may fold a folder's lines under it.
- The changeset's type, its JSON and the receipt change shape. Breaking, which is allowed before ampoule is public; snapshot tests change with it.
- A folder's permissions changed after it was made are not carried.

## Alternatives considered

- **Track only empty directories.** Shorter, but a folder that becomes empty during a session appears in the changeset, and one that gains a file disappears, so the same folder is listed or not by what else happened. Rejected.
- **Compare directories by change time too,** as `docker diff` does. Every parent of every change would be listed. Rejected.
- **Remove the folders an apply leaves empty.** It would remove a folder the user keeps empty on purpose. Rejected: the world says which folders exist.
- **A trailing `/` on a directory's path** in place of a kind. A path is then text to parse, and a link to a directory is ambiguous. Rejected.

## Open questions

- None for this piece.

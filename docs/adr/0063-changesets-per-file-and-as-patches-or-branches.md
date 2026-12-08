---
number: 0063
title: "A changeset applied per file, bulk operations that skip conflicts, and a changeset as a git patch or branch"
type: piece
status: Approved
date: 2026-12-08
amends: [0009, 0053]
needs: [0005, 0009, 0025, 0052, 0053]
---
# ADR 0063: A changeset applied per file, bulk operations that skip conflicts, and a changeset as a git patch or branch

## Context

An apply writes a changeset to the caller's folder ([ADR 0009](0009-the-sandbox-command.md), [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md)). Today it is all or nothing: one path that changed on the caller's side, or was changed again in the copy since the review, refuses the whole apply with `workspace_changed` or `change_moved`, and nothing is written. A large review with one conflicting file must be listed and applied again, path by path, by hand. Plan item 2.9 names this as the loop's friction.

A conflict can be settled only by the person: by taking one side, or by merging the two in tools they trust. ampoule does not merge automatically. An automatic merge can produce a result that looks right and is not, and it fails silently, where the rule is to fail loudly rather than return a silently wrong result.

The person needs the copy's version of a file to merge it, and a standard form to review it in their own tools. A patch and a branch are that form, for a project in git. Git holds the base they are made against: the copy keeps only the file list and the change times of its starting state, not the contents ([ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) rejected keeping first versions), so the original contents must come from the project's history.

**Measured** (2026-12-07, this Mac, recorded with ledgerbook as `kept-git`, a git repository of 30,587 files and a 197 MB `.git`, made from a copy of the cargo registry sources; [`measurements/adr-0063/`](../../measurements/adr-0063/)). Median of 10 runs after 2 warm-ups, git 2.54.0:

| Git step | Median | Note |
|---|---|---|
| `rev-parse HEAD` | 30.5 ms | the cost of starting git once |
| `read-tree HEAD` into a temporary index | 56.1 ms | the index of the whole project |
| `write-tree` | 37.9 ms | |
| `diff --cached --name-status` | 25.7 ms | |
| `commit-tree` | 31.7 ms | |
| `hash-object -w` of one file, one process | 31.1 ms | |
| `hash-object -w --stdin-paths`, 1 file | 31.4 ms | |
| `hash-object -w --stdin-paths`, 100 files | 38.1 ms | |
| `hash-object -w --stdin-paths`, 1,000 files | 81.8 ms | |

Starting git costs about 30 ms, so one git process per changed file would cost about 31 ms each, and 100 files about 3 s. The changed files must be hashed in one process. A patch or a branch for a few changes on this project costs about 0.2 s. `update-ref` and the copy's own object writes are not measured on their own.

## Decision

### Apply per file

- **Each listed path is written on its own,** if it passes the checks of [ADR 0005](0005-the-command-sandbox.md) and [ADR 0052](0052-directories-in-the-changeset.md) (`workspace_changed`) and the change-time check of [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) (`change_moved`). The other paths of the same apply are written as usual. Nothing refused is written.
- **Each path is still written beside its place and renamed in,** so a program still writing a file cannot put a half-written file into the caller's folder. The journal ([ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md)) lists the paths the apply is about to write, and an interrupted apply is finished at the next open as before.
- **The result names what was refused.** The apply returns what it wrote and, for each refused path, its code and path. The command exits 2 when any path was refused, and 0 when none was. `--json` lists `applied` and `refused`. A revert exits 2 when it left a conflict, and `--json` lists `skipped`.
- The commands that apply a run's changes (`vm run --apply`, `vm session --apply`, `vm shell --apply`) apply the same way. A refused path is left out and named on standard error, the command exits 2, and its JSON says `applied: false`.
- This amends [ADR 0009](0009-the-sandbox-command.md) (the apply of `--apply` and its refusal, which wrote nothing) and [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) (all or nothing).

### Bulk operations never take a conflict

- **A conflict** is a path changed in the copy and changed on the caller's side since its starting point.
- **An apply or a revert with no paths** (every listed change) **skips** each conflict and reports it by path. It writes or reverts every other path.
- **A named path** that is a conflict is handled only when named:
  - `apply PATH` refuses it with `workspace_changed`, and writes nothing for it;
  - `revert PATH` takes the caller's present version, as [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) says, and the copy's change to it is dropped.
- So a conflict is settled by the person naming it: by reverting it to the caller's version, or by merging the copy's version (from the patch or branch below) and applying again.
- This amends [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) (revert: the caller's version wins for every path it is given, and without paths it reverts every change, conflicts included).

### A changeset as a git patch

- **`ampoule kept patch ID [--out FILE]`** writes the kept copy's changes as a git patch against its base commit, to standard output or to `FILE`. It applies with `git apply`, and a person reviews it in their own tools.
- **The base commit** is the source's `HEAD` when the copy was made. It is kept in the copy's state, not read from the copy's `HEAD`, because a command in the copy may commit and move it.
- **It holds what `ampoule kept show` lists:** the changes not yet applied or reverted. A path applied earlier is in the project already, so it is not in the patch.
- **Paths the ignore files leave out** ([ADR 0025](0025-ignored-paths-out-of-the-review.md)) are not in it. Directories are not in a git patch: a deleted directory's files are deletions, and an empty directory is not carried.
- **The copy's `.git` is not in it.** A commit made in the copy is git's own state, not a change to the project's files.
- **How it is made:** in a scratch repository (below), with a temporary index: `read-tree` of the base, then the changed files hashed in one `hash-object -w --stdin-paths`, then `update-index` for each path (a symbolic link as a link, with its target as the blob), then `diff --cached` against the base.
- **The scratch repository** is a bare repository in a temporary folder, with a copy of the kept copy's objects, cloned where the system can and copied otherwise. Git writes what it hashes into the store it is given, and it refreshes the time of an object it finds already there. An alternate store would therefore change the copy: a file whose content the base already has would be listed as a change of the copy. So the objects are copied, and the copy's own `.git`, index and working tree are not written.
- **Conflicts are included.** The patch holds the copy's version of every path the changeset lists, so a person merges it with the caller's file. The patch does not check the caller's folder.

### A changeset as a git branch

- **`ampoule kept branch ID NAME`** creates branch `NAME` in the source repository, with one commit on the base commit that holds the changeset. The commit is made in the scratch repository and fetched from it, so its objects are in the source.
- **It does not touch the source's working tree, its index or its current branch.** It refuses with `branch_exists` when `NAME` exists in the source, and writes nothing then.
- The commit's message is "Changes made in a sandbox copy". Its author is the identity git has on this machine. The command sets none: without one, git refuses, and the command fails with `git_unavailable` and git's reason.

### Errors

Four new codes, each a row of the error table ([ADR 0005](0005-the-command-sandbox.md)):

| Code | When |
|---|---|
| `not_a_repository` | The copy was not made from a git repository with a commit, or the source is not one now (patch or branch) |
| `git_unavailable` | `git` is not on the `PATH`, or it fails in a way that is not a refusal |
| `branch_exists` | The branch named by `kept branch` already exists in the source |
| `branch_invalid` | The branch name is not one git allows |

`change_moved` and `workspace_changed` stay as they are, now per path in an apply's result.

### Where the code lives

- Changes to the apply, the revert rule and the base commit are in `ampoule-clone` (the adapter of the kept copy) and `ampoule-sandbox` (the port's types and error table).
- The git steps are in one module of `ampoule-clone`, and they are the only code that runs `git`. The patch and the branch run in the scratch repository, with a temporary index. The checks of the project and the fetch into it run in the project, with `-C`. No call uses a shell.
- The command is an adapter: `kept patch` and `kept branch` call the library and print its answer.

### Criteria

| Criterion | How it is checked |
|---|---|
| A refused path does not stop the other paths of an apply, and nothing refused is written | Workspace contract tests, updated; a test with one conflicting path among several |
| An interrupted per-file apply is finished at the next open | The fault-injection test of ADR 0053, unchanged, on the per-file apply |
| A bulk apply or revert skips a conflict and reports it; a named one is refused (apply) or takes the caller's version (revert) | Workspace contract tests |
| The base commit is the source's `HEAD` at the copy's creation, even after the copy commits | A test: a command in the copy commits, the patch is still against the original base |
| A patch applies with `git apply` to a clean checkout of the base and gives the copy's tree | An integration test with real git |
| Symbolic links, executable bits, deletions and added files are in the patch and in the branch | Integration tests with real git |
| A branch is created in the source, with its commit's tree equal to the copy's; the source's working tree, index and branch are unchanged | Integration test with real git |
| `not_a_repository`, `branch_exists` and `branch_invalid` are refused with their codes and write nothing; the patch and the branch leave the copy's changes as they were | Integration tests with real git; the CLI test of kept commands |
| `git_unavailable` is refused with git's reason | Not yet tested (see Open questions) |
| The `schema` output of `kept patch`, `kept branch`, the apply's `refused` list and the revert's `skipped` list is validated, and the whole schema is snapshotted | The CLI test of kept commands, and the schema snapshot |
| Patch and branch on the 30,587-file project | Recorded with ledgerbook as `kept-git-patch`; reported, not a limit. See Measured below |

### Measured

After the build, on the same 30,587-file project with one change in the kept copy, the release command, recorded with ledgerbook as `kept-git-patch` (2026-12-07, 10 runs each after 2 warm-ups; batches `20261207T234742-42d1` and `20261207T234806-9d06`; [`measurements/adr-0063/`](../../measurements/adr-0063/)). Median wall time:

| Command | Median | Against `kept show` |
|---|---|---|
| `ampoule kept show` (the baseline, without git) | 412 ms | |
| `ampoule kept patch` | 529 ms | +117 ms |
| `ampoule kept branch` | 678 ms | +266 ms |

Most of the time is the process and the listing, which ADR 0053 already has. The git steps add about a tenth of a second for a patch and about a quarter of a second for a branch. The patch's extra time includes copying the copy's objects into the scratch repository, which here is 197 MB and clones with APFS.

## Consequences

**Positive**
- A conflict costs the person one named path, not a new review of the whole changeset.
- A patch or a branch is the standard form a person reviews and merges with the tools they already use. ampoule does not guess a merge.
- The copy's changes become reviewable in git's own terms, for any project in git, at about 0.2 s.

**Negative**
- Projects not in git get no patch or branch output (`not_a_repository`). They still get the per-file apply and the conflict rule.
- `git` must be on the `PATH` for those two commands, and ampoule runs it. It is the first program ampoule runs for the review.
- A conflicting path can be left out of a bulk apply and stay in the kept copy until named. `ampoule kept show` lists it.
- A kept copy made before this ADR has no base commit, so its patch and branch are refused with `not_a_repository`.
- A patch or a branch copies the copy's object store into a scratch repository. Where the system clones (APFS, reflink) that is fast; where it does not, each call copies the whole `.git/objects` again. That is not measured on such a system, and a project with a large history pays for it on each call.
- A branch needs an identity on the machine, as any commit does. Without one, the command fails with `git_unavailable`.

## Alternatives considered

- **An automatic three-way merge on apply.** Rejected: a merge can give a result that looks right and is not, and fails silently. Left to the person, with the patch and branch as the means.
- **All or nothing, as now.** Rejected: one conflicting file blocks the whole changeset ([plan](../plan.md) item 2.9).
- **A bulk apply that takes the copy's version of a conflict.** Rejected: it overwrites a change the person made, without a named decision.
- **Keeping the first versions of every file, and diffing ourselves.** Rejected by [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md): a second copy of every file at each start, and a diff algorithm as a new dependency.
- **The copy's `HEAD` as the base.** Rejected: a command in the copy that commits moves it, and the patch would be against the wrong base.
- **`git add -A` in the copy, then diff.** Rejected: git's ignore rules are not the ignore set of [ADR 0025](0025-ignored-paths-out-of-the-review.md), so the patch could differ from the changeset.
- **One `hash-object` process per changed file.** Rejected by the measurement: about 31 ms each.
- **A libgit2 binding instead of the `git` program.** Rejected for now: a new native dependency that builds on every system, for two commands. The `git` program is on the systems ampoule supports where git is used, and a missing one is a typed refusal.

## Open questions

- **Projects not in git.** Patch and branch output could come from the copy's starting state if it were kept. That costs the copy of every file (see the alternatives), and is not decided here.
- **Directories in a patch.** An empty directory is not carried. Whether it should be is for the person who reviews one.
- **The cost where the system cannot clone.** Measured only with APFS. On Linux or Windows without reflink, the copy's object store is copied on each call. How long that takes on a large project is not yet measured.
- **`git_unavailable` is not covered by a test.** A test with `git` removed from the `PATH` would cover it.
- **Exit 2 of `vm run --apply` with a refused path** was checked by hand on this Mac, with a user's edit made while the guest ran. It is not automated: it needs a VM and an image that the real-VM tests do not yet run here. The real-VM revert test of [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) was not run for the same reason.

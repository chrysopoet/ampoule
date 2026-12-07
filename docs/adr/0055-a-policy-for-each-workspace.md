---
number: 0055
title: "A policy for each workspace: one file and its lock in ampoule's folder of the workspace, read by default"
type: piece
status: Approved
date: 2026-12-06
amends: [0026, 0042]
needs: [0009, 0023, 0026, 0042]
---
# ADR 0055: A policy for each workspace: one file and its lock in ampoule's folder of the workspace, read by default

## Context

A VM sandbox run reads a policy from `--policy PATH`, or takes the default policy, the base image with no pack and no host ([ADR 0026](0026-the-default-policy.md)). The lock of a policy's packs is the file beside it ([ADR 0042](0042-toolchain-versions-resolved-on-the-users-machine.md)). Where a person keeps the file is theirs to choose, so:

- each run in a project has to be given the same `--policy`, or it silently runs with the default;
- another product that runs the same project in ampoule's VM cannot find what the person granted, and keeps a second list: its own hosts, its own packs;
- `ampoule toolchain lock` needs to be told which policy it locks.

ampoule already has a folder per workspace from workroom ([ADR 0009](0009-the-sandbox-command.md)), where it keeps the copies. A policy is about one project, which is what a workspace is.

## Decision

- **A workspace's policy is `policy.toml` in ampoule's folder of the workspace,** and its lock is `policy.lock` beside it. `ampoule-data` gives both paths; the policy file's format does not change.
- **Read by default.** A run, a sandbox session and a shell without `--policy` read the workspace's policy when it is there, and the default policy when it is not. `--policy PATH` still wins, for a file kept elsewhere. Which one was read is in the receipt (`policy`: `workspace`, `file` or `default`) and in the `--json` answer.
- **One function decides,** in the library: `ampoule_policy::Source::find(&locations, &workspace, given)` returns which policy to read and its lock, so every caller, the command and another product, gets the same answer.
- **`ampoule toolchain lock` without `--policy`** writes the lock of the workspace's policy.
- **`ampoule policy init`** writes the default policy there, with a comment on each field, for a person to edit; it refuses when a file is there. **`ampoule policy path`** prints where it is. Both find the workspace as `vm run` does, and ask on a terminal when there is none ([ADR 0023](0023-a-workspace-made-on-first-use.md)).
- **The file is the person's.** ampoule writes it only through `policy init`, and never edits it: a pack is added to `toolchains` by the person, then locked.
- **Deleting a workspace removes its policy,** with the rest of ampoule's folder of it, as workroom deletes a product's folder.

### Criteria

| Criterion | How it is checked |
|---|---|
| Without `--policy`, a run reads the workspace's policy when there is one and the default when there is none; `--policy` wins over both | Consumer tests of `Source::find`; CLI tests |
| The receipt and the `--json` answer say which policy was read | Snapshot tests |
| `toolchain lock` without `--policy` writes `policy.lock` beside the workspace's policy | CLI test with the fake download |
| `policy init` writes a file `parse` accepts, refuses when one is there, and asks for a workspace only on a terminal | CLI tests |
| The schema describes `policy init`, `policy path` and the new receipt field | Schema snapshot |

Checked on 2026-12-07: the policy tests (the source's order, its lock, its name; the default text read back as the default) and the CLI tests (`policy init` once then `policy_exists`, `policy path`, a `vm run` and a `vm session` with no `--policy` reading the workspace's policy, `toolchain lock` with none needing a workspace) pass, and the receipt carries `policy` (`ampoule-receipt-14`). As built: `vm run` keeps reading a policy piped on standard input when it is not a terminal, as the input rule of the command-line principles says, so its order is `--policy`, standard input, the workspace's, the default; the receipt says `standard_input` for it. `Source::find` takes the file given, whether standard input carries the policy, and the workspace's file, which the caller gets from `ampoule-data`, so `ampoule-policy` does not depend on the locations crate. `toolchain lock` with no `--policy` uses the workspace of the current folder.

## Consequences

**Positive**
- A project's grants are in one place, read by every run and by every product that uses ampoule's VM for it.
- A person stops repeating `--policy`.

**Negative**
- The policy is in ampoule's data folder, not in the project: it is not committed with the project, and a person finds it with `ampoule policy path`.
- A run can change its grants because the file changed, not its command line; the receipt says which file was read.

## Alternatives considered

- **A file in the project,** such as `ampoule.toml` at its root. It could be committed and shared, but a project's file would grant hosts and secrets on every machine that clones it, chosen by whoever wrote it. Rejected: grants are the person's on their machine.
- **Each product keeps its own list.** The same project would be granted differently by each product. Rejected.
- **Only `--policy`, as now.** Rejected for the reasons above.

## Open questions

- None for this piece.

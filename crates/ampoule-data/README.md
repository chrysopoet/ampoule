# ampoule-data

Where ampoule keeps its files ([ADR 0009](../../docs/adr/0009-the-sandbox-command.md)). It depends on workroom (in its own repository) and its file-system adapter, by path, and on nothing else of ampoule.

## What it answers

| Question | Answer |
|---|---|
| Which workspace is this directory in? | `Locations::workspace_of(dir)`: the one whose main directory is `dir` or above it. Never creates one |
| Make it on first use, with no question | `locate_or_create_workspace(dir)`: the workspace of `dir`, or workroom's proposal created; says whether it made it ([ADR 0023](../../docs/adr/0023-a-workspace-made-on-first-use.md)) |
| Make it on first use, asking the user | `create_workspace_asking(dir, input, output)`: workroom's questions (the main directory when the repository root is not `dir`, then the name), then the workspace created. The caller asks only on a terminal |
| Hold the workspace while a run works | `Locations::hold(&workspace)`: `rename` and `delete` are refused while the hold lives |
| Where are the disk images of a run's read-only grants? | `disks_dir(&workspace)`: `~/.chrysopoet/workspaces/<name>/ampoule/disks/`, made for its owner only when first asked for ([ADR 0044](../../docs/adr/0044-read-only-grants-as-disks.md)) |
| Where are a run's copies? | `copies_dir(&workspace)`: `~/.chrysopoet/workspaces/<name>/ampoule/copies/`, made when first asked for |
| Where is a secret's value? | `read_secret(&workspace, name)`: the file `…/ampoule/secrets/<NAME>`, without its trailing newline. `None` when there is no file. A file that others can read is refused |
| Where is the guest image? | `image_dir(digest)`: `~/.chrysopoet/ampoule/images/<digest>/rootfs`. Not per project, so no workspace is named |
| Where is the runner? | `runner_beside(exe)`: `ampoule-krun-runner` beside the `ampoule` binary, never on the `PATH` |

No environment variable names a location.

A workspace's policy is `policy.toml` in ampoule's folder of the workspace (`policy_file`), its lock `policy.lock` beside it ([ADR 0055](../../docs/adr/0055-a-policy-for-each-workspace.md)).

Kept copies of the VM sandbox are in `<home>/.chrysopoet/ampoule/kept` (`kept_dir`), not in a workspace: forks of one serve several agents ([ADR 0053](../../docs/adr/0053-a-kept-copy-applied-and-reverted-many-times.md)).

## Errors

`DataError` says what happened: no workspace for a directory, no home directory, a workroom refusal, a secret that cannot be read or is readable by others, a bad digest, or another file-system error. The command maps each to its code.

## Tests

`tests/locations.rs` runs on a home directory of the test's own, with real workroom folders: a directory with no workspace is refused and none is created; a first use makes workroom's proposal once, or what the user answered, and never the home directory; a hold keeps the workspace from `delete`; a secret is read without its newline; a readable-by-others secret is refused; the image is outside the workspaces.

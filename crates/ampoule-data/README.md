# ampoule-data

Where ampoule keeps its files ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)). It depends on workroom (in its own repository) and its file-system adapter, by path, and on nothing else of ampoule.

## What it answers

| Question | Answer |
|---|---|
| Which workspace is this directory in? | `Locations::workspace_of(dir)`: the one whose main directory is `dir` or above it. Never creates one |
| Make it on first use, with no question | `locate_or_create_workspace(dir)`: the workspace of `dir`, or workroom's proposal created; says whether it made it |
| Make it on first use, asking the user | `create_workspace_asking(dir, input, output)`: workroom's questions (the main directory when the repository root is not `dir`, then the name), then the workspace created. The caller asks only on a terminal |
| Delete a workspace a run made for itself | `delete_workspace(&workspace)`: through workroom, with every product's data; its main directory is not touched, and a held workspace is refused |
| Hold the workspace while a run works | `Locations::hold(&workspace)`: `rename` and `delete` are refused while the hold lives |
| Where are the disk images of a run's read-only grants? | `disks_dir(&workspace)`: `~/.chrysopoet/workspaces/<name>/ampoule/disks/`, made for its owner only when first asked for |
| Where are a run's copies? | `copies_dir(&workspace)`: `~/.chrysopoet/workspaces/<name>/ampoule/copies/`, made when first asked for |
| Under which account is a secret kept in the secret store? | `secret_account(&workspace, name)`: `<id>/secret/<NAME>`, the id that of ampoule's folder of the workspace, in its file `store-id`. The id moves with the folder, so a renamed workspace keeps its secrets, and a new one of an old name has none of the old one's |
| Under which account is the receipt key kept? | `receipt_key_account()`: `<id>/receipt-key`, the id that of ampoule's own folder, `~/.chrysopoet/ampoule/store-id`. Not per project |
| Where is the guest image? | `image_dir(digest)`: `~/.chrysopoet/ampoule/images/<digest>/rootfs`. Not per project, so no workspace is named |
| Where is the runner? | `runner_beside(exe)`: `ampoule-krun-runner` beside the `ampoule` binary, never on the `PATH`; `belljar_runner_beside(exe)`: the belljar tier's `ampoule-belljar-runner`, the same way |

No environment variable names a location.

A workspace's policy is `policy.toml` in ampoule's folder of the workspace (`policy_file`), its lock `policy.lock` beside it.

Kept copies of the VM sandbox are in `<home>/.chrysopoet/ampoule/kept` (`kept_dir`), not in a workspace.

## Errors

`DataError` says what happened: no workspace for a directory, no home directory, a workroom refusal, a `store-id` file ampoule did not write, a bad digest, or another file-system error. The command maps each to its code.

An id is 128 bits from the system's random source, written beside its place and linked in, so processes that make it at once agree on one. It is a name, not a secret.

## Tests

`tests/locations.rs` runs on a home directory of the test's own, with real workroom folders: a directory with no workspace is refused and none is created; a first use makes workroom's proposal once, or what the user answered, and never the home directory; a hold keeps the workspace from `delete`, and a deleted workspace is gone with its data while its folder stays; a secret's account is stable, kept across a rename and not given to a new workspace of the old name; the receipt key's account is the user's, apart from every workspace's and every other home's; an id ampoule did not write is refused; threads that make the id at once agree on one; the image is outside the workspaces.

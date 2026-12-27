# ampoule-clone

The workspace adapter of [`ampoule-sandbox`](../ampoule-sandbox/README.md) on this machine ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)). It depends on `ampoule-sandbox` and carboy's walk, and must not depend on any other adapter. It holds no rule: what changed and whether it may be applied are decided by the core.

## Interface

`DiskCloner::new(base)` is a `Cloner` that puts each copy in a folder of its own under `base`; `with_strategy` picks `Strategy::Clone` or `Strategy::Copy`. It makes `DiskWorkspace`s.

```rust
use ampoule_clone::DiskCloner;
use ampoule_sandbox::Cloner;

let mut workspace = DiskCloner::new("/data/copies").clone_workspace("/work/project".as_ref())?;
// a command runs with workspace.root() as its folder ...
let changes = workspace.changes()?;
workspace.apply(&changes)?; // or the reviewed part of them; or drop it, to delete
# Ok::<(), ampoule_sandbox::Error>(())
```

## Layer

`LayerCloner::new(base)` is the `Cloner` the VM sandbox uses. Its `LayerWorkspace` gives the caller's folder, read-only, as the lower layer of an overlay the guest mounts (`Workspace::layer`), and a folder of its own for what the command writes. `with_kept(dir)` keeps it into `dir`, and `LayerKept::new(dir)` is that store. Each layer is a folder `<id>/`.

| Entry | What it is |
|---|---|
| `upper/` | What the command wrote, as overlayfs writes it, in the form [`ampoule-upper`](../ampoule-upper/README.md) reads and writes: on macOS a whiteout or a special file is an empty file with the `user.containers.override_stat` attribute; a folder made again has `trusted.overlay.opaque`. The belljar runner writes it |
| `work/` | overlayfs's own folder |
| `state.json` | Its source, initial ignore rules, when it was made, the starting point after the last apply, when the session started, and when each path was first listed |

- **What changed** is read from `upper/`: a file is changed when its bytes, size or mode differ from the caller's; a whiteout, or a file over a folder, deletes the path and what is under it that the copy saw. A file the caller added or changed under it after the layer first changed the folder is the caller's, not a deletion.
- **A conflict** is a path of the caller's folder changed after the start of the session in which it was first listed, or after the last apply or discard. Folders are not judged by time: a folder an apply would remove is refused while it holds what the apply does not delete.
- **Ignore rules** come from one walk at creation. Only the text and locations of regular `.gitignore` files and `.git/info/exclude` are retained for review. Later edits leave that review unchanged, including after reopening. Older kept layers lack this snapshot, so no host ignore rules suppress their changes.
- **A hold** (`Workspace::hold`) takes the kept layer's session lease while its caller reads `upper/`, such as to make a seed of it: a session and a hold refuse each other (`kept_copy_busy`), so no guest writes the folder while it is read.
- **The contracts:** `tests/layer_contract.rs` runs the workspace and kept-copy contracts on the layer, macOS only, writing the upper folder as the overlay does.

## Kept copies

The kept copies of `DiskCloner`, which the VM sandbox no longer uses.


`DiskCloner::with_kept(dir)` keeps a workspace into `dir` on `keep`; `DiskKept::new(dir)` is the store. Each kept copy is a folder `<id>/`:

| Entry | What it is |
|---|---|
| `root/` | The copy |
| `state.json` | Its source, when it was kept, the starting point of each path on both sides, and the ignore files as the copy was made |
| `lock` | Locked by every operation that writes the state, while it runs |
| `session` | Locked by the sandbox session that runs on the copy: its lease, with the process id and the time |
| `applying.json` | The journal of an apply under way: written after every file is staged beside its place, removed once the state is written. The next operation that finds it runs the commit again, which skips what was done |

A discard writes into the copy in place, keeping a file's inode, because a guest that holds the copy open through virtio-fs sees a file replaced by a rename as missing for some seconds.

## How it copies

| System | `Strategy::Clone` | Where it cannot |
|---|---|---|
| macOS | `clonefile` of the whole folder (APFS) | copies each file |
| Linux | `FICLONE` for each file (a file system with reflinks) | copies it |
| Windows | copies; block cloning is not used yet | |

- **Put `base` on the folder's file system,** or every file is copied.
- **Links** are copied as links on every system; on Windows a link needs the privilege to make one, and a refusal is reported, not skipped ([ADR 8d5k](../../docs/adr/2026-12-10-144631-8d5k-one-behaviour-on-every-system.md)).
- **Replace while applying:** a file of the copy is read with delete sharing on Windows, so a save of it is not refused during an apply; this is not shown on Wine, which refuses any replace of an open file ([ADR 8d5k](../../docs/adr/2026-12-10-144631-8d5k-one-behaviour-on-every-system.md)).
- **Change time:** on Unix the file's change time. **On Windows the modification time,** which a program can put back, so a change that restores it is missed there. Windows is built and linted, not run.
- **A coarse clock:** after each snapshot the adapter waits until a change would get a later time, so a change made at once is found on any file system.
- **Apply** writes those of the changes it is given that are changes of the copy, each beside its place and renamed in, so a path is never half written.
- **Ignore files**: read from the copy right after it is made, which is the project as it was: `.git/info/exclude`, then every `.gitignore` in path order, each with its folder. The core decides with them.
- **`unsafe`** is only in `src/sys.rs` (`clonefile` and `FICLONE`), with a comment on each block.

## Git

When a command commits in the copy, use `ampoule kept branch ID NAME` to
bring back its files. The new branch includes later uncommitted changes too.
It preserves the original base and leaves the copy's commits, references
and index in the copy. A patch follows the same rule for project files.
Review still lists changed files under `.git`. Applying those individual
files can change the source repository's Git state.

[`git.rs`](src/git.rs) is the only code in this crate that runs `git`. It serves `ampoule kept patch` and `ampoule kept branch`, which take a kept copy's changes against the commit the copy was made from. That commit is the project's `HEAD` at the copy's creation, kept in its state, so a later commit in the project does not move it.

- **Patch.** Built in a scratch bare repository with a temporary index: the base commit's tree, then the changed paths read from the copy. It lists unapplied changes only, as `kept show` does. Ignored paths are left out, the copy's `.git` is excluded, and a conflicting path carries the copy's version. Applying it with `git apply` on a clean checkout of the base gives the copy's tree.
- **Branch.** One commit on the base, with the message `Changes made in a sandbox copy` and the machine's git identity as author. The working tree, the index and the current branch are not touched. An existing branch name is `branch_exists`, and a name git does not allow is `branch_invalid`; both write nothing.
- **Refusals.** A project with no commit is `not_a_repository`, and a `git` that is missing or fails is `git_unavailable`.

## Speed

A copy's snapshot is read with carboy's walk, another product: each folder listed with the system's bulk call (`getattrlistbulk` on macOS), one folder at a time ([ADR 494k](../../docs/adr/2026-12-08-145326-494k-the-vm-runner-its-errors-memory-and-workspace-walk.md)). A layer's changes are read from its upper folder, so they cost what the command wrote.

| Program | Measures |
|---|---|
| `measurements/workspace/workspace.rs` | One copy's phases (the copy, the changes, the removal), as a ledgerbook run: `ledgerbook run -- target/release/examples/workspace SOURCE COPIES` |
| `measurements/workspace/changeset.rs` | Reading 100 changes in 100,000 files, by the copy, the layer and carboy's line refreshed and diffed; `ledgerbook spec run crates/ampoule-clone/measurements/workspace/changeset.toml` |

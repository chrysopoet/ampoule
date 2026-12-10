# ampoule-clone

The workspace adapter of [`ampoule-sandbox`](../ampoule-sandbox/README.md) on this machine ([ADR 0003](../../docs/adr/0003-the-command-sandbox.md)). It depends on `ampoule-sandbox` and must not depend on any other adapter. It holds no rule: what changed and whether it may be applied are decided by the core.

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

`LayerCloner::new(base)` is the `Cloner` the VM sandbox uses ([ADR 0056](../../docs/adr/0056-a-world-without-a-copy.md)). It copies nothing: its `LayerWorkspace` gives the caller's folder, read-only, as the lower layer of an overlay the guest mounts (`Workspace::layer`), and a folder of its own for what the command writes. `with_kept(dir)` keeps it into `dir`, and `LayerKept::new(dir)` is that store. Each layer is a folder `<id>/`:

| Entry | What it is |
|---|---|
| `upper/` | What the command wrote, as overlayfs writes it. On macOS a whiteout or a special file is an empty file with the `user.containers.override_stat` attribute; a folder made again has `trusted.overlay.opaque` |
| `work/` | overlayfs's own folder |
| `state.json` | Its source, when it was made, the starting point after the last apply, when the session started, and when each path was first listed |

- **What changed** is read from `upper/`: a file is changed when its bytes, size or mode differ from the caller's; a whiteout deletes the path and what is under it.
- **A conflict** is a path of the caller's folder changed after the start of the session in which it was first listed, or after the last apply. Folders are not judged by time.
- **The ignore files** are read from the caller's folder, for the folders above the changes.

## Kept copies

The kept copies of `DiskCloner`, which the VM sandbox no longer uses.


`DiskCloner::with_kept(dir)` keeps a workspace into `dir` on `keep`; `DiskKept::new(dir)` is the store ([ADR 0046](../../docs/adr/0046-a-kept-copy-applied-and-reverted-many-times.md)). Each kept copy is a folder `<id>/`:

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
- **Links** are copied as links on every system; on Windows a link needs the privilege to make one, and a refusal is reported, not skipped ([ADR 0080](../../docs/adr/0080-symbolic-links-are-made-the-same-way-on-every-system.md)).
- **Replace while applying:** a file of the copy is read with delete sharing on Windows, so a save of it is not refused during an apply; this is not shown on Wine, which refuses any replace of an open file ([ADR 0082](../../docs/adr/0082-reads-do-not-block-a-replace-on-windows.md)).
- **Change time:** on Unix the file's change time. **On Windows the modification time,** which a program can put back, so a change that restores it is missed there. Windows is built and linted, not run.
- **A coarse clock:** after each snapshot the adapter waits until a change would get a later time, so a change made at once is found on any file system.
- **Apply** writes those of the changes it is given that are changes of the copy, each beside its place and renamed in, so a path is never half written.
- **Ignore files** (ADR 0022): read from the copy right after it is made, which is the project as it was: `.git/info/exclude`, then every `.gitignore` in path order, each with its folder. The core decides with them.
- **`unsafe`** is only in `src/sys.rs` (`clonefile` and `FICLONE`), with a comment on each block.

## Speed

A snapshot is read by one thread per processor, sixteen at most, sharing a queue of folders, with [`ampoule-walk`](../ampoule-walk/README.md) ([ADR 0013](../../docs/adr/0013-a-workspace-read-by-several-threads.md)). `examples/workspace.rs` measures one workspace's phases (the copy, the changes, the removal) and prints them as a ledgerbook run: `ledgerbook run -- target/release/examples/workspace SOURCE COPIES`.

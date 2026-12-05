# ampoule-sandbox

The core of the sandbox ([ADR 0005](../../docs/adr/0005-the-command-sandbox.md), [ADR 0004](../../docs/adr/0004-the-sandbox-mechanism.md)): the types and ports of a command's world, and the rules that decide what a run changed. It depends on nothing and knows no system. The network joins it in its own piece.

## Interface

| Item | Is |
|---|---|
| `Cloner` | The port: `clone_workspace` copies a caller's folder into a `Workspace` |
| `Workspace` | A copy of the folder: `root` (where a command writes), `changes`, `apply`, `discard`. Dropping it discards it |
| `Machine`, `Guest` | The ports of the machine: `boot` a guest in a `World` (the image, the `Grant`s, memory, processors); the guest's `check`, `exec` and `stop` |
| `boot_checked` | Validates the world, boots, checks, and stops a guest that fails: the only way to get a guest that may run a command |
| `verify_start` | The start checks: no network interface, mounts equal to the grants with their access, the expected agent build |
| `Snapshot`, `Entry`, `Kind`, `Stamp` | A folder's files and links at one moment, each with its kind and change time |
| `Changeset` | `added`, `changed` and `deleted` paths. `between` finds them from two snapshots; `check_applicable` says whether they may still be applied |
| `Error`, `ErrorCode` | `WorkspaceCloneFailed`, `WorkspaceChanged`, `WorkspaceFailed`, `PolicyInvalid`, `SandboxUnsupported`, `SandboxUnavailable`, `StartCheckFailed`, `GuestLost`. A caller matches the code, whose text `ErrorCode::as_str` gives; the table of codes is in `error.rs` |

## Rules this crate owns

- **A change is found by change time,** which a program cannot set, and by kind. Content and modification time are never compared, so a file whose modification time was put back is still found.
- **A rename is a delete and an add.** Directories are not tracked: an empty one is not an entry.
- **A changeset is applied only if every path it touches is as it was** when the copy was made. Otherwise it is refused with the first such path, before anything is written.

The adapters are [`ampoule-clone`](../ampoule-clone/README.md) for the workspace and [`ampoule-krun`](../ampoule-krun/README.md) for the machine, and their contracts is in [`ampoule-testkit`](../ampoule-testkit/README.md).

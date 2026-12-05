# ampoule-sandbox

The core of the sandbox ([ADR 0005](../../docs/adr/0005-the-command-sandbox.md), [ADR 0004](../../docs/adr/0004-the-sandbox-mechanism.md)): the types and ports of a command's world, and the rules that decide what a run changed. It depends on nothing and knows no system.

## Interface

| Item | Is |
|---|---|
| `Cloner` | The port: `clone_workspace` copies a caller's folder into a `Workspace` |
| `Workspace` | A copy of the folder: `root` (where a command writes), `changes`, `apply` (of the changes given), `ignore_files` (as the copy was made), `discard`. Dropping it discards it |
| `IgnoreRules`, `IgnoreFile` | Which changes stay out of the review ([ADR 0028](../../docs/adr/0028-ignored-paths-out-of-the-review.md)): git's ignore rules over the project's ignore files, less the request's `review` patterns. `ignores`, `hides`, `split` |
| `Machine`, `Guest` | The ports of the machine: `boot` a guest in a `World` (the image and its digest, the `Grant`s, memory, processors, the relay); the guest's `check`, `exec` and `stop`. A world's `trust` is a certificate the guest must trust (the relay's authority, from `Relay::trust_anchor`, ADR 0020). `exec` takes a `GuestCommand` with an optional time limit, interruption flag and `OutputSink`: it returns `TimedOut` or `Interrupted` with the output so far, and gives the sink each piece of output, with its `Stream`, as it comes (ADR 0027) |
| `Images` | The port of the guest image: `digest` reads the digest of a folder ([ADR 0011](../../docs/adr/0011-the-image-of-a-run.md)) |
| `NativeRequest`, `NativeFile`, `GpuGrant`, `Confiner` | The native sandbox ([ADR 0017](../../docs/adr/0017-the-engine-sandbox-on-macos.md), [ADR 0022](../../docs/adr/0022-the-vm-and-the-native-sandbox.md)): what a program is run with (its folder, its program inside it, its arguments with `{files}`, its files, its read-only folders, whether it listens, whether it may use the GPU), the rules a request meets (`validate`), the GPU grant and whether the sandbox can hold the program to it (`GpuGrant::of`), and the port that starts it confined as an `ampoule::Service` and says whether it can withhold the GPU (`can_withhold_gpu`) |
| `boot_checked` | Validates the world, boots, checks, and stops a guest that fails. Returns the guest and the report the checks passed |
| `verify_start` | The start checks: no network interface, mounts equal to the grants with their access, the expected agent build |
| `Sandbox`, `Request`, `Session`, `Run` | Running commands (ADR 0008, ADR 0011, ADR 0015, [ADR 0027](../../docs/adr/0027-the-sandbox-session.md)): `Sandbox::open` clones the request's folder, checks the image's digest before and after it clones the image, opens a relay, and boots and checks a guest on the image clone. The `Session` runs commands one after another with `exec`, each over the copy the ones before it wrote, starting in `/work`; `finish` stops the guest, removes the image clone, and returns one `Run`: the `Receipt` of every command, the changes left out of the review (`ignored`), and the workspace; `Run::apply` writes the reviewed changes. Every command gets `NON_INTERACTIVE` (`CI=1`, `PAGER=cat`, `GIT_PAGER=cat`, `EDITOR=true`, `GIT_TERMINAL_PROMPT=0`, `TERM=dumb`) under its own variables ([ADR 0030](../../docs/adr/0030-a-command-never-waits-for-input.md)). A command's exit, time limit and interruption are outcomes; an error ends the session and discards the copies, and a dropped session is discarded. `Sandbox::run(request, command)` is `open`, one `exec`, `finish` |
| `PackMount`, `DEFAULT_PATH` | A toolchain pack a request mounts ([ADR 0033](../../docs/adr/0033-toolchain-packs-as-built.md)): read-only at `/toolchains/<tool>` as a grant, its `bin` first on every command's `PATH` before `DEFAULT_PATH`, and named in the receipt (`ToolchainRecord`) |
| `EgressRules::hosts_line`, `refused_hosts`, `denied_body` | A denial's policy line ([ADR 0031](../../docs/adr/0031-a-denial-names-the-policy-line.md)): the hosts a run refused that a `hosts` line could allow, the line with them added, and the relay's `403` body that names it |
| `Receipt` | What a run did and was allowed to do: the image digest, the grants, the hosts and secret bindings (names only), the relay's decisions, the changeset (what is reviewed), how many changes were left out (`IgnoredCount`), the start checks, and each command (`CommandRecord`: its arguments and how it ended). No secret value. Its JSON form and its signature are [`ampoule-receipt`](../ampoule-receipt/README.md)'s (ADR 0019) |
| `Snapshot`, `Entry`, `Kind`, `Stamp` | A folder's files and links at one moment, each with its kind and change time |
| `Changeset` | `added`, `changed` and `deleted` paths. `between` finds them from two snapshots; `check_applicable` says whether they may still be applied |
| `Error`, `ErrorCode` | `WorkspaceCloneFailed`, `WorkspaceChanged`, `WorkspaceFailed`, `PolicyInvalid`, `SandboxUnsupported`, `SandboxUnavailable`, `StartCheckFailed`, `GuestLost`, `EgressFailed`, `SecretMissing`, `ImageMismatch`. A caller matches the code, whose text `ErrorCode::as_str` gives; the table of codes is in `error.rs` |

## Rules this crate owns

- **A change is found by change time,** which a program cannot set, and by kind. Content and modification time are never compared, so a file whose modification time was put back is still found.
- **A rename is a delete and an add.** Directories are not tracked: an empty one is not an entry.
- **A guest boots a clone of its image, never the image,** and only a clone of an image whose digest was the request's both before and after the clone was made. What a command wrote outside its grants goes with the clone.
- **A changeset is applied only if every path it touches is as it was** when the copy was made. Otherwise it is refused with the first such path, before anything is written.
- **A change the project ignores is not reviewed and not applied,** unless the request's `review` names it. The ignore files are the project's as the copy was made, so a command's change to them hides nothing. The matching follows git's rules, and `tests/git_agrees.rs` checks it against git.

The adapters are [`ampoule-clone`](../ampoule-clone/README.md) for the workspace and [`ampoule-krun`](../ampoule-krun/README.md) for the machine, [`ampoule-relay`](../ampoule-relay/README.md) for the network and [`ampoule-image`](../ampoule-image/README.md) for the image, and their contracts are in [`ampoule-testkit`](../ampoule-testkit/README.md).

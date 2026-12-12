# ampoule-cli

The `ampoule` command. It parses arguments, calls the ampoule libraries, with [`sequester`](https://github.com/chrysopoet/sequester) and its process adapter for starting programs, and prints the answer. It holds no logic another caller would need. `ampoule --help` lists the commands and flags, and `ampoule schema` prints the shape of every `--json` output and every error code.

## Commands

| Command | Does |
|---|---|
| `ampoule vm run --workspace DIR [--init] [--policy FILE] [--timeout D] [--apply] [--json] -- PROGRAM [ARGS...]` | The VM sandbox: runs a command in a Linux microVM over a copy of the project in `DIR`, with only what the TOML policy grants. The copy is deleted unless `--apply`. No GPU. Unix only. See [ADR 0007](../../docs/adr/0007-the-sandbox-command.md) and [ADR 0018](../../docs/adr/0018-the-vm-and-the-native-sandbox.md) |
| `ampoule vm shell --workspace DIR [--policy FILE] [--init] [--apply] [-- PROGRAM [ARGS...]]` | A program (`sh` by default) on a terminal in the VM sandbox, with this terminal attached: keys and window sizes go to the guest. Needs a terminal; refuses with `usage` otherwise, naming `vm session`. The changes and receipt as for `vm run`. See [ADR 0029](../../docs/adr/0029-a-terminal-in-the-guest.md) |
| `ampoule vm session --workspace DIR [--policy FILE] [--init] [--apply] [--keep] [--kept ID]` | A sandbox session: many commands, one per line of standard input as JSON, in one VM sandbox over one copy of the project; one JSON event per line on standard output. `--keep` keeps the copy, `--kept` opens on a kept copy, as it was left (ADR 0055). See [ADR 0021](../../docs/adr/0021-the-sandbox-session.md), [ADR 0046](../../docs/adr/0046-a-kept-copy-applied-and-reverted-many-times.md) and below |
| `ampoule kept list\|show ID\|apply ID [PATH...] [--yes]\|discard ID [PATH...] [--yes]\|delete ID [--yes]` | Kept copies ([ADR 0046](../../docs/adr/0046-a-kept-copy-applied-and-reverted-many-times.md)): list them, show one's changes, apply or discard them in part or whole (whole after a confirmation or `--yes`), delete one (after its id is typed, or `--yes`). Unix only |
| `ampoule native run --folder DIR [--file NAME=PATH]... [--read-only DIR]... [--listen] [--socket NAME] [--gpu] [--json] -- PROGRAM [ARGS...]` | The native sandbox: runs a program (a path inside `DIR`) under the system's own sandbox (the App Sandbox on macOS, Landlock on Linux) until it exits or Ctrl-C, and reports how it ended, its peak memory, its standard error's tail and its GPU and socket grants. `{files}` in an argument is the folder of the `--file` files, `{socket}` the path it binds its socket at. macOS and Linux. See [ADR 0014](../../docs/adr/0014-the-engine-sandbox-on-macos.md), [ADR 0015](../../docs/adr/0015-the-engine-sandbox-on-linux.md) and [ADR 0018](../../docs/adr/0018-the-vm-and-the-native-sandbox.md) |
| `ampoule receipt verify [--file FILE] [--json]` | Checks the signature of a run's receipt, from the document `vm run --json` printed or the `finished` event of `vm session`. A receipt that does not verify exits 3. See [ADR 0016](../../docs/adr/0016-signed-receipts.md) |
| `ampoule policy init [--workspace DIR] [--init]`, `ampoule policy path [--workspace DIR]` | The workspace's policy ([ADR 0048](../../docs/adr/0048-a-policy-for-each-workspace.md)): `init` writes the default with a comment on each field, and the project's toolchains found from its marker files, locked beside it ([ADR 0051](../../docs/adr/0051-a-workspace-policy-from-the-projects-toolchains.md)), and the registry hosts of those toolchains, the git remote's host and a `GIT_TOKEN` bound to it, written commented out and named on standard error, so none is allowed until the user removes its `#` ([ADR 0067](../../docs/adr/0067-the-first-policy-proposes-registry-and-git-hosts.md)), refused when one is there (`policy_exists`); `path` says where it is and whether it is there. The VM sandbox's commands read it when no `--policy` is given (`vm run` reads standard input first when it is not a terminal) |
| `ampoule toolchain lock [--policy FILE] TOOL@VERSION... [--json]` | Resolves each pack on this machine from its vendor's published checksums (node, go, rust), and pins its rows in the lock beside the policy file (without `--policy`, the workspace's), its path with the extension `lock` ([ADR 0036](../../docs/adr/0036-toolchain-versions-resolved-on-the-users-machine.md)). A pack the shipped catalog has is reviewed and not locked. The answer is `toolchain_lock` in `ampoule schema` |
| `ampoule receipt key [--json]` | Prints this user's public receipt key, made in the secret store the first time |
| `ampoule secret set NAME [--workspace DIR] [--json]`, `ampoule secret delete NAME [--workspace DIR] [--yes] [--json]` | A workspace's secrets ([ADR 0066](../../docs/adr/0066-secrets-and-the-receipt-key-in-the-keychain.md)), kept in the system's secret store: the macOS Keychain; another system has none yet (`secret_store_unsupported`). `set` reads the value from standard input, never from an argument: on a terminal, one line typed without echo. `delete` asks for the name to be typed, or `--yes`. The answers are `secret_set` and `secret_delete` in `ampoule schema`. Unix only |
| `ampoule schema` | Prints the JSON Schema of every `--json` output, of what commands read (`input`: the VM sandbox's policy, `vm session`'s line), of `vm session`'s events, and every error code |

## `vm run`

| | |
|---|---|
| The workspace | `DIR`'s workspace. When it has none: on a terminal, workroom's questions are asked (the main directory when the repository root is not `DIR`, then the name) and the answer is made; with no terminal, `--init` makes workroom's proposal, and without it the run is refused with `no_workspace`. What is made is said on standard error ([ADR 0020](../../docs/adr/0020-a-workspace-made-on-first-use.md)). The run holds the workspace, so `workroom rename` and `delete` wait |
| The policy | `--policy FILE`, or standard input. When standard input is a terminal and there is no `--policy`, the default policy ([ADR 0023](../../docs/adr/0023-the-default-policy.md)): the workspace alone, no host, the `base` image this build pins, said on standard error. Its schema is under `input` |
| The image and the runner | The image is `~/.chrysopoet/ampoule/images/<digest>/rootfs`; the runner is `ampoule-krun-runner` beside the binary. No environment variable names either. A missing base image is fetched from the lock's release asset and checked ([ADR 0028](../../docs/adr/0028-the-image-fetched-on-first-use.md)); another missing image, or a failed fetch, is `sandbox_unavailable`, naming `image/build` |
| Toolchain packs | The policy's `toolchains` ([ADR 0027](../../docs/adr/0027-toolchain-packs-as-built.md)): a pack that neither the shipped catalog nor the lock beside the policy file has is refused before anything is made (`toolchain_unknown`, which names `toolchain lock`); one this machine does not have is fetched into `~/.chrysopoet/ampoule/toolchains/` after the image and the runner are found, said on standard error; every pack is a read-only disk image written from its checked tree ([ADR 0037](../../docs/adr/0037-toolchain-packs-as-read-only-disks.md)), and is checked against its stamp beside the boot, before the command runs |
| The receipt key and the secrets | In the system's secret store, the macOS Keychain, under the service `ampoule` ([ADR 0066](../../docs/adr/0066-secrets-and-the-receipt-key-in-the-keychain.md)): the key is made there the first time, and a secret the policy names is read there; one with no value is `secret_missing`. A store that refuses (locked, or no way to ask the user to allow ampoule's access, as over SSH) is `secret_store_failed`; a system with none is `secret_store_unsupported` |
| Read-only grants | A read-only grant of a folder of at least 1,000 files averaging under 256 KiB is given as a disk, an image written in `~/.chrysopoet/workspaces/<name>/ampoule/disks/` when the run starts and removed when it ends; any other grant is a share. The policy says nothing of it; the receipt's `grants` say `share` or `disk` ([ADR 0038](../../docs/adr/0038-read-only-grants-as-disks.md)). A disk is a snapshot: what the host changes in the folder during the run is not seen. A name that is not UTF-8 in such a folder is refused (`grant_entry_unsupported`), and an image that cannot be written is `grant_image_failed` |
| The copies | `~/.chrysopoet/workspaces/<name>/ampoule/copies/`, removed when the run ends |
| A refused host | `policy_line` in the JSON document, and a line on standard error without `--json`: the policy's `hosts` line with every host the run refused added ([ADR 0025](../../docs/adr/0025-a-denial-names-the-policy-line.md)). `vm session` gives it in each `exited` event and in `finished` |
| The review | The changes the project's ignore files cover are left out, and not applied, unless the policy's `review` names them; the report and the receipt's `ignored` count them ([ADR 0022](../../docs/adr/0022-ignored-paths-out-of-the-review.md)) |
| Output | Without `--json`: the command's output on standard output and standard error as it comes, then a report on standard error. With `--json`: one document, `outcome`, `changeset`, `receipt`, `applied`, `usage` |
| The world's memory | `usage` in the JSON document and in `vm session`'s `finished` event, and the world's peak memory in the report: the figures of the process that holds the VM, with the names `native run` uses. Not in the receipt ([ADR 0035](../../docs/adr/0035-a-vm-run-reports-its-worlds-memory.md)) |
| Interrupted (Ctrl-C) | The copy is deleted, and the command exits 130 with an `interrupted` error |

## `vm session`

| | |
|---|---|
| The workspace, the image, the runner, the key, the copies | As for `vm run` |
| The policy | `--policy FILE`, or the default policy, as for `vm run`; standard input carries the commands |
| Input | One command per line, as JSON: `argv`, and optional `dir`, `env`, `timeout_ms` (`vm_session_command` under `input` in `ampoule schema`). Blank lines are skipped |
| Output | One JSON object per line, always (`vm_session_event`): `output` as a command writes (its number, its stream, the text), `exited` when it ends, `refused` for a line that is not a command (nothing ran; the session goes on), and at the end of input `finished`: the changeset, the signed receipt of every command, and whether it was applied |
| A command's time limit | Stops it in the guest; the session goes on |
| A failure | Ends the session, deletes the copy, and is the command's error, as for `vm run` |
| Interrupted (Ctrl-C) | The running command is stopped, the copy deleted, and the command exits 130 |

## `native run`

| | |
|---|---|
| The helpers | macOS: `ampoule-cell` beside the binary, its signed copies in `~/.chrysopoet/ampoule/cells/`. Linux: `ampoule-confine` beside the binary, each run's folder in `~/.chrysopoet/ampoule/native-runs/` |
| The GPU | Off unless `--gpu`. Linux withholds its devices without it. macOS cannot withhold it: the run still goes, and the report says so. The JSON's `gpu` gives `granted` (what was asked) and `enforced` (whether the system can withhold it) |
| The socket | With `--socket NAME`, the program may serve on a Unix socket and, without `--listen`, on nothing else. The path to connect to, a link in `~/.chrysopoet/ampoule/sockets/`, is printed on standard error as the program starts. Linux withholds a socket without it; macOS cannot, and the report says so ([ADR 0040](../../docs/adr/0040-a-unix-socket-in-the-native-sandbox.md)) |
| Output | Without `--json`: the program's standard error tail and a report on standard error. With `--json`: one document, `native_run` in `ampoule schema` |



## Streams of `run`

| | Without `--json` | With `--json` |
|---|---|---|
| The program's standard output | ours, as it is written | our standard error, when it ends |
| The program's standard error | ours | ours |
| The report | standard error, one line | standard output, the only thing there |

## Exit codes

| Code | When |
|---|---|
| 0 | The program ran, whatever its own exit code or its time limit; the report says how it ended |
| 1 | The program could not be started, the machine failed, or the secret store refused (`secret_store_failed`) |
| 2 | The request was wrong, such as a time limit with no unit; for `vm run` and `native run`, also a policy or request that is not valid, no workspace, a secret with no value, an unsupported system (`secret_store_unsupported` too), or a changed file on `--apply` |
| 3 | `receipt verify`: the receipt does not verify (`receipt_invalid`) |
| 130 | Interrupted (Ctrl-C or SIGTERM); the program and everything it started were stopped, or a disk image being written was stopped and removed |
| 141 | Standard output was closed |

## Test

`tests/cli.rs` runs the real binary and validates every `--json` output and error against the schema the command prints; the schema is snapshot-tested. `tests/architecture.rs` checks the dependencies between the crates, and that only the platform adapters have `unsafe` code. `tests/documentation.rs` keeps the main README short and runs its Use example in a real microVM (ignored by default, as the other real runs). The real-VM session test `vm::a_real_sandbox_session_runs_commands_over_one_copy` in `tests/cli.rs` is in the Local 5 min (macOS) group, with the libkrun contracts ([ADR 0003](../../docs/adr/0003-the-command-sandbox.md)): `cargo test -p ampoule-cli --test cli a_real_sandbox -- --ignored --test-threads 1` with `AMPOULE_TEST_IMAGE` set. The tests of `receipt key`, `receipt verify` with a valid receipt, and `secret` that reach the Keychain are in the 1-hour group (ignored, macOS): each runs with a home of its own, so its accounts are its own, and removes the items it made; the real-VM runs link the user's built libkrun into their home. On Linux and Windows the same commands are checked to answer `secret_store_unsupported`.

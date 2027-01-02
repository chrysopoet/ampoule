# poet-sandbox-cli

The `poet-sandbox` command. It parses arguments, calls the poet-sandbox libraries, with [`poet-proc`](https://github.com/chrysopoet/proc) and its process adapter for starting programs, and prints the answer. It holds no logic another caller would need. `poet-sandbox --help` lists the commands and flags, and `poet-sandbox schema` prints the shape of every `--json` output and every error code.

## Commands

| Command | Does |
|---|---|
| `poet-sandbox run [--workspace DIR] [--policy FILE] [--allow-host HOST]... [--secret NAME=HOST[,HOST...]]... [--no-detect] [--timeout D] [--apply] [--keep] [--seed PATH=DIGEST]... [--json] -- PROGRAM [ARGS...]` | Zero-config VM run: auto-detects the Git root and initializes project storage via `poet-workspace`, auto-detects Rust/Go/Node/Python toolchains when no policy file exists, merges inline host and secret grants, runs offline over a CoW clone, and keeps pending changes for `poet-sandbox diff` / `apply` / `discard` unless `--apply`. Output schema: `run` (`vm_run` plus `kept`). Unix only. |
| `poet-sandbox diff [ID] [--id ID] [--workspace DIR] [--stat] [PATH...] [--json]` | Shows pending changes of the current project's latest kept copy (or an explicit ID) as a unified Git patch, or a path summary with `--stat`. Output schema: `diff`. Unix only. |
| `poet-sandbox apply [ID] [--id ID] [--workspace DIR] [--dry-run] [--expect FILE] [PATH...] [--json]` | Applies pending changes from the current project's latest kept copy (or an explicit ID) to the project and removes the copy when no changes remain. Refuses conflicting host edits with exit 2. Unix only. |
| `poet-sandbox discard [ID] [--id ID] [--workspace DIR] [--dry-run] [--expect FILE] [PATH...] [--json]` | Discards pending changes from the current project's latest kept copy (or an explicit ID) and removes the copy when no changes remain. Unix only. |
| `poet-sandbox session run [--id ID] [--workspace DIR] [--policy FILE] [--allow-host HOST]... [--secret NAME=HOST[,HOST...]]... [--no-detect] [--timeout D] [--json] -- PROGRAM [ARGS...]` | Runs a command inside the current project's latest kept copy (or `--id`, or a fresh kept copy if none exists) and keeps the copy for subsequent checkpoints, rewinds and review. Output schema: `run`. Unix only. |
| `poet-sandbox session checkpoint NAME [--id ID] [--workspace DIR] [--json]`, `poet-sandbox session checkpoints [--id ID] [--workspace DIR] [--json]`, `poet-sandbox session rewind NAME [--id ID] [--workspace DIR] [--json]` | Saves, lists and restores named copy-on-write checkpoints on a kept copy, undoing bash filesystem writes (edits, new files and deletions) before applying. Output schemas: `session_checkpoint`, `session_checkpoints`, `session_rewind`. Unix only. |
| `poet-sandbox swarm --input TEXT... [--input-file FILE] [--writable] [--workspace DIR] [--policy FILE] [--allow-host HOST]... [--secret NAME=HOST[,HOST...]]... [--no-detect] [--timeout D] [--json] -- PROGRAM [ARGS...]` | Runs `<PROGRAM>` once to warm a `poet-vm` world, then clones it in parallel for each input with signed receipts (and per-clone changesets with `--writable`). Output schema: `swarm`. Unix only. |
| `poet-sandbox fork --call TEXT [--actual TEXT] [--priority normal\|idle] [--writable] [--workspace DIR] [--policy FILE] [--allow-host HOST]... [--secret NAME=HOST[,HOST...]]... [--no-detect] [--timeout D] [--json] -- PROGRAM [ARGS...]` | Warms `<PROGRAM>`, speculatively starts a background fork for `--call`, and adopts its signed receipt and changeset if `--actual` (default `--call`) matches or discards it on mismatch. Output schema: `fork`. Unix only. |
| `poet-sandbox vm run --workspace DIR [--init] [--policy FILE] [--timeout D] [--apply] [--seed PATH=DIGEST]... [--json] -- PROGRAM [ARGS...]` | The VM sandbox: runs a command in a `poet-vm` world, a process VM with no guest kernel, over a copy of the project in `DIR`, with only what the TOML policy grants. The copy is deleted unless `--apply`. `--seed` shows a seed, see [Seeds](#seeds). No GPU. Unix only. |
| `poet-sandbox vm shell --workspace DIR [--policy FILE] [--init] [--apply] [-- PROGRAM [ARGS...]]` | A program (`sh` by default) on a terminal in the VM sandbox, with this terminal attached: keys and window sizes go to the guest. Needs a terminal; refuses with `usage` otherwise, naming `vm session`. The changes and receipt as for `vm run`. |
| `poet-sandbox vm session --workspace DIR [--policy FILE] [--init] [--apply] [--keep] [--kept ID] [--seed PATH=DIGEST]...` | A sandbox session: many commands, one per line of standard input as JSON, in one VM sandbox over one copy of the project; one JSON event per line on standard output. `--keep` keeps the copy, `--kept` opens on a kept copy, as it was left; `--seed` goes with `--keep` but not with `--kept`. See below |
| `poet-sandbox seed make --kept ID --path PATH [--only SUB]... --label TEXT`, `poet-sandbox seed list [--workspace DIR]`, `poet-sandbox seed delete DIGEST [--workspace DIR] [--yes]` | Seeds, see [Seeds](#seeds): make one from a kept copy, list the workspace's, delete one (after its digest is typed, or `--yes`). The answers are `seed_make`, `seed_list` and `seed_delete` in `poet-sandbox schema`. Unix only |
| `poet-sandbox kept list\|show ID\|apply ID [PATH...] [--yes]\|discard ID [PATH...] [--yes]\|delete ID [--yes]\|patch ID [PATH...] [--out FILE]\|branch ID NAME` | Kept copies: list them, show one's changes, apply or discard them in part or whole (whole after a confirmation or `--yes`), delete one (after its id is typed, or `--yes`). `patch` writes the changes as a git patch against the commit the copy was made from, to standard output or `--out`; `branch` makes a branch in the project's repository holding them as one commit, without touching the working tree, the index or the current branch. Both need a project with a commit and `git` on the `PATH`, and `branch` a name that does not exist (see [`poet-sandbox-clone`](../poet-sandbox-clone/README.md#git)). Unix only |
| `poet-sandbox native run --folder DIR [--file NAME=PATH]... [--read-only DIR]... [--listen] [--socket NAME] [--gpu] [--json] -- PROGRAM [ARGS...]` | The native sandbox: runs a program (a path inside `DIR`) under the system's own sandbox (the App Sandbox on macOS, Landlock on Linux) until it exits or Ctrl-C, and reports how it ended, its peak memory, its standard error's tail and its GPU and socket grants. `{files}` in an argument is the folder of the `--file` files, `{socket}` the path it binds its socket at. macOS and Linux. |
| `poet-sandbox receipt verify [--file FILE] [--json]` | Checks the signature of a run's receipt, from the document `vm run --json` printed or the `finished` event of `vm session`. A receipt that does not verify exits 3. |
| `poet-sandbox policy init [--workspace DIR] [--init]`, `poet-sandbox policy path [--workspace DIR]` | The workspace's policy: `init` writes the default with a comment on each field, and the project's toolchains found from its marker files (each locked beside it the first time a run needs it), and the registry hosts of those toolchains, the git remote's host and a `GIT_TOKEN` bound to it, and the read-only folders of a Rust project's Cargo path dependencies, written commented out and named on standard error, so none is allowed until the user removes its `#`, refused when one is there (`policy_exists`); `path` says where it is and whether it is there. The VM sandbox's commands read it when no `--policy` is given (`vm run` reads standard input first when it is not a terminal) |
| `poet-sandbox toolchain lock [--policy FILE] KIND@VERSION... [--json]` | Builds each pack on this machine with `poet-sandbox-packs`'s installer for its kind, in the install world (a VM that reaches only the installer's hosts), keeps it as a disk image, and pins its digest in the lock beside the policy file (without `--policy`, the workspace's), its path with the extension `lock`. A pack the lock names and this machine keeps is not built again. A run does the same for a pack it needs, so this is optional. The answer is `toolchain_lock` in `poet-sandbox schema`. Unix only |
| `poet-sandbox receipt key [--json]` | Prints this user's public receipt key, made in the secret store the first time |
| `poet-sandbox secret set NAME [--workspace DIR] [--json]`, `poet-sandbox secret delete NAME [--workspace DIR] [--yes] [--json]` | A workspace's secrets, kept in the system's secret store: the macOS Keychain; another system has none yet (`secret_store_unsupported`). `set` reads the value from standard input, never from an argument: on a terminal, one line typed without echo. `delete` asks for the name to be typed, or `--yes`. The answers are `secret_set` and `secret_delete` in `poet-sandbox schema`. Unix only |
| `poet-sandbox schema` | Prints the JSON Schema of every `--json` output, of what commands read (`input`: the VM sandbox's policy, `vm session`'s line), of `vm session`'s events, and every error code |

## `vm run`

| | |
|---|---|
| The workspace | `DIR`'s workspace. When it has none: on a terminal, workspace questions are asked (the main directory when the repository root is not `DIR`, then the name) and the answer is made; with no terminal, `--init` makes the default proposal, and without it the run is refused with `no_workspace`. What is made is said on standard error. The run holds the workspace, so `poet-workspace rename` and `delete` wait |
| The policy | `--policy FILE`, or standard input. When standard input is a terminal and there is no `--policy`, the default policy: the workspace alone, no host, the `base` image this build pins, said on standard error. Its schema is under `input` |
| The machine and its root | Every VM run is a `poet-vm` world ([ADR kk9u](../../docs/adr/belljar-runner-and-packs.md)), rooted in the userland pack, which the first run builds and keeps in the packs' folder. The runner is `poet-sandbox-vm-runner` beside the binary, signed with its crate's `hypervisor.entitlements`; no environment variable names it. A missing runner is `sandbox_unavailable`, naming the file; a system without a `poet-vm` platform (Linux, Windows) is `sandbox_unsupported`. The receipt's `checks.build` names the runner's build |
| Toolchain packs | The policy's `toolchains`, each `KIND@VERSION` of a kind `poet-sandbox-packs` serves (rust, node, go, python, userland): a reference that is not one is refused before anything is made (`toolchain_unknown`). A pack this machine does not keep is built by its installer in the install world, in a work folder in the system's temporary folder, after the image and the runner are found, said on standard error (that it is the first run on this machine, then how many seconds the install took), and kept in `~/.chrysopoet/poet-sandbox/toolchains/` as a read-only disk image written from the pack tree, checked against its digest; one the lock does not name is then locked beside the policy file, and one the lock names must come out with its digest (`toolchain_mismatch`). A failed install is `toolchain_install_failed`, with the installer's last line of standard error. Each image is checked against its stamp beside the boot, before the command runs. On macOS, when the work volume ignores case, each userland or Python build uses its own temporary case-sensitive APFS image |
| The receipt key and the secrets | In the system's secret store, the macOS Keychain, under the service `poet-sandbox`: the key is made there the first time, and a secret the policy names is read there; one with no value is `secret_missing`. A store that refuses (locked, or no way to ask the user to allow access, as over SSH) is `secret_store_failed`; a system with none is `secret_store_unsupported` |
| Read-only grants | A read-only grant of a folder of at least 1,000 files averaging under 256 KiB is given as a disk, an image written in `~/.chrysopoet/workspaces/<name>/poet-sandbox/disks/` when the run starts and removed when it ends; any other grant is a share. The policy says nothing of it; the receipt's `grants` say `share` or `disk`. A disk is a snapshot: what the host changes in the folder during the run is not seen. A name that is not UTF-8 in such a folder is refused (`grant_entry_unsupported`), and an image that cannot be written is `grant_image_failed` |
| The copies | `~/.chrysopoet/workspaces/<name>/poet-sandbox/copies/`, removed when the run ends |
| A refused host | `policy_line` in the JSON document, and a line on standard error without `--json`: the policy's `hosts` line with every host the run refused added. `vm session` gives it in each `exited` event and in `finished` |
| The review | The changes the project's ignore files cover are left out, and not applied, unless the policy's `review` names them; the report and the receipt's `ignored` count them |
| Output | Without `--json`: the command's output on standard output and standard error as it comes, then a report on standard error. With `--json`: one document, `outcome`, `changeset`, `receipt`, `applied`, `usage` |
| The world's memory | `usage` in the JSON document and in `vm session`'s `finished` event, and the world's peak memory in the report: the figures of the process that holds the VM, with the names `native run` uses. Not in the receipt |
| Interrupted (Ctrl-C) | The copy is deleted, and the command exits 130 with an `interrupted` error |

## `vm session`

| | |
|---|---|
| The workspace, the image, the runner, the key, the copies | As for `vm run` |
| The policy | `--policy FILE`, or the default policy, as for `vm run`; standard input carries the commands |
| Input | One JSON operation per line (`vm_session_command` under `input` in `poet-sandbox schema`): a command (`argv`, optional `op: "exec"`, `dir`, `env`, `timeout_ms`), `checkpoint` / `checkpoints` / `rewind`, or warm-world `keep` / `swarm` / `fork` / `adopt` / `discard_forks`. Blank lines are skipped |
| Output | One JSON object per line, always (`vm_session_event`): `output`, `exited`, `checkpointed`, `checkpoints`, `rewound`, `kept`, `swarm`, `forked`, `adopted`, `forks_discarded`, `error`, `refused` (a bad line; nothing ran and the session goes on), and at the end of input `finished`: the changeset, the signed receipt of every command, and whether it was applied |
| A command's time limit | Stops it in the guest; the session goes on |
| A failure | Ends the session, deletes the copy, and is the command's error, as for `vm run` |
| Interrupted (Ctrl-C) | The running command is stopped, the copy deleted, and the command exits 130 |

## Export selected changes

Use `poet-sandbox kept patch ID src tests/example.rs --out changes.diff` to export just the changes under `src` and to `tests/example.rs`. Paths are relative to the copy and each must match a change. Pass the paths you reviewed in the session to exclude unrelated build output. Without paths, the patch includes all pending changes, including ignored files. Omit `--out` to print the patch.

## Seeds

A seed is a folder a guest made once, such as dependencies or a build's output, kept as a read-only image and named by its SHA-256, so a later run does not make it again.

| | |
|---|---|
| Making one | `seed make` writes an image of the folder `--path` of a kept copy, as its guest left it, or only of the paths `--only` names under it; one that is not there is listed in `missing`, and the rest are kept. Links stay links and are never followed; devices, sockets and pipes are left out. Refused while a session holds the copy (`kept_copy_busy`), and when the copy has no folder of its own at the path (`seed_source_missing`) |
| The store | `~/.chrysopoet/workspaces/<name>/poet-sandbox/seeds/` (owner only): `<digest>.img`, written in one step with mode 0600, and `<digest>.toml` beside it with the label, the path and when it was made |
| Using one | `--seed PATH=DIGEST` on `vm run` and `vm session`, repeatable. `PATH` is relative to the project, not empty, with no `..`; `DIGEST` is 64 lowercase hex digits; a seed may not lie in another. Checked before a world starts: the store has the image (`seed_not_found`), its SHA-256 is still `DIGEST` (`seed_changed`), and the project has nothing at `PATH` that the guest is shown, a path the policy's `skip` hides being free (`seed_path_shown`) |
| In the run | The guest sees the seed at `/work/PATH`, under its copy's upper folder: it reads it, and what it writes there stays in the copy. Those changes are counted in `ignored`, and never reviewed, applied or kept: `--keep` discards what lies at a seed's path before the copy is kept, so `kept patch` and `kept apply` never reach it, and `--kept` takes no seed. The receipt's `seeds` names each by path and digest |

## `native run`

| | |
|---|---|
| The helpers | macOS: `poet-sandbox-cell` beside the binary, its signed copies in `~/.chrysopoet/poet-sandbox/cells/`. Linux: `poet-sandbox-confine` beside the binary, each run's folder in `~/.chrysopoet/poet-sandbox/native-runs/` |
| The GPU | Off unless `--gpu`. Linux withholds its devices without it. macOS cannot withhold it: the run still goes, and the report says so. The JSON's `gpu` gives `granted` (what was asked) and `enforced` (whether the system can withhold it) |
| The socket | With `--socket NAME`, the program may serve on a Unix socket and, without `--listen`, on nothing else. The path to connect to, a link in `~/.chrysopoet/poet-sandbox/sockets/`, is printed on standard error as the program starts. Linux withholds a socket without it; macOS cannot, and the report says so |
| Output | Without `--json`: the program's standard error tail and a report on standard error. With `--json`: one document, `native_run` in `poet-sandbox schema` |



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
| 1 | The program could not be started, the machine failed, the secret store refused (`secret_store_failed`), or a seed's image changed in the store (`seed_changed`) |
| 2 | The request was wrong, such as a time limit with no unit; for `vm run` and `native run`, also a policy or request that is not valid, no workspace, a secret with no value, an unsupported system (`secret_store_unsupported` too), or a changed file on `--apply`; for seeds, a seed the store lacks (`seed_not_found`), one at a path the guest is shown (`seed_path_shown`), or a kept copy with no folder at the path (`seed_source_missing`) |
| 3 | `receipt verify`: the receipt does not verify: its signature (`receipt_invalid`), or its boundary log (`receipt_log_broken` with the index of the first changed decision, `receipt_log_seal`, `receipt_log_head`, `receipt_log_malformed`) |
| 130 | Interrupted (Ctrl-C or SIGTERM); the program and everything it started were stopped, or a disk image being written was stopped and removed |
| 141 | Standard output was closed |

## Test

On Apple silicon with the userland pack already kept, run the two real VM regressions from the workspace root. They check partial apply during a host edit and the next guest's first read after a discard. Each uses a disposable home.

```sh
cargo build --workspace
POET_SANDBOX_TEST_TOOLCHAINS="$HOME/.chrysopoet/poet-sandbox/toolchains" cargo test -p poet-sandbox-cli --test cli real_vm_ -- --ignored --test-threads 1
```

`tests/cli.rs` runs the real binary and validates every `--json` output and error against the schema the command prints; the schema is snapshot-tested. `tests/architecture.rs` checks the dependencies between the crates, and that only the platform adapters have `unsafe` code. `tests/documentation.rs` keeps the main README short and runs its Use example in the native sandbox (ignored by default: it makes an App Sandbox helper whose container stays). The real-VM session test `vm::a_real_sandbox_session_runs_commands_over_one_copy` in `tests/cli.rs` is in the Local 5 min (macOS) group, with the `poet-vm` machine's contract: `cargo test -p poet-sandbox-cli --test cli a_real_sandbox -- --ignored --test-threads 1`, with the runner built and the userland pack kept. The tests of `receipt key`, `receipt verify` with a valid receipt, and `secret` that reach the Keychain are in the 1-hour group (ignored, macOS): each runs with a home of its own, so its accounts are its own, and removes the items it made. Also in the 1-hour group, since it needs the network: `vm::a_fresh_machine_builds_every_pack_with_no_guest_image_and_a_rust_project_builds` runs on a home with no guest image and no pack, so the userland is built from the bootstrap root and Rust's, Node's, Go's and Python's packs in worlds rooted in it, and a Rust project builds with them (about 5 minutes). On Linux and Windows the same commands are checked to answer `secret_store_unsupported`.

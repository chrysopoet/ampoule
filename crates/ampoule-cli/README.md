# ampoule-cli

The `ampoule` command. It parses arguments, calls [`ampoule`](../ampoule/README.md) and [`ampoule-process`](../ampoule-process/README.md), and prints the answer. It holds no logic another caller would need. `ampoule --help` lists the commands and flags, and `ampoule schema` prints the shape of every `--json` output and every error code.

## Commands

| Command | Does |
|---|---|
| `ampoule run [--timeout D] -- PROGRAM [ARGS...]` | Runs the program under supervision, and reports its exit code, time and peak memory |
| `ampoule sandbox run --workspace DIR [--policy FILE] [--timeout D] [--apply] [--json] -- PROGRAM [ARGS...]` | Runs a command in a sandbox over a copy of the project in `DIR`, with only what the TOML policy grants. The copy is discarded unless `--apply`. Unix only. See [ADR 0009](../../docs/adr/0009-the-sandbox-command.md) |
| `ampoule engine run --engine DIR [--file NAME=PATH]... [--read-only DIR]... [--serves] [--json] -- PROGRAM [ARGS...]` | Runs an engine's program (a path inside `DIR`) confined (the App Sandbox on macOS, Landlock on Linux) until it exits or Ctrl-C, and reports how it ended, its peak memory and its standard error's tail. `{files}` in an argument is the folder of the `--file` copies. macOS and Linux. See [ADR 0017](../../docs/adr/0017-the-engine-sandbox-on-macos.md) and [ADR 0018](../../docs/adr/0018-the-engine-sandbox-on-linux.md) |
| `ampoule receipt verify [--file FILE] [--json]` | Checks the signature of a run's receipt, from the document `sandbox run --json` printed. A receipt that does not verify exits 3. See [ADR 0019](../../docs/adr/0019-signed-receipts.md) |
| `ampoule receipt key [--json]` | Prints this user's public receipt key |
| `ampoule schema` | Prints the JSON Schema of every `--json` output, of the sandbox policy (`input`), and every error code |

## `sandbox run`

| | |
|---|---|
| The workspace | `DIR` must be inside a workspace (`workroom init`). The run holds it, so `workroom rename` and `delete` wait |
| The policy | `--policy FILE`, or standard input; never read from a terminal. Its schema is under `input` |
| The image and the runner | The image is `~/.chrysopoet/ampoule/images/<digest>/rootfs`; the runner is `ampoule-krun-runner` beside the binary. No environment variable names either |
| The receipt key | `~/.chrysopoet/ampoule/keys/receipt.key`, mode 0600 |
| The engine sandbox's helpers | macOS: `ampoule-cell` beside the binary, its signed copies in `~/.chrysopoet/ampoule/cells/`. Linux: `ampoule-confine` beside the binary, each run's folder in `~/.chrysopoet/ampoule/engine-runs/` |
| The copies | `~/.chrysopoet/workspaces/<name>/ampoule/copies/`, removed when the run ends |
| Output | Without `--json`: the command's output on standard output, a report on standard error. With `--json`: one document, `outcome`, `changeset`, `receipt`, `applied` |
| Interrupted (Ctrl-C) | The copy is discarded, and the command exits 130 with an `interrupted` error |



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
| 1 | The program could not be started, or the machine failed |
| 2 | The request was wrong, such as a time limit with no unit; for `sandbox run`, also a policy that is not valid, no workspace, a secret with no value, an unsupported system, or a changed file on `--apply` |
| 3 | `receipt verify`: the receipt does not verify (`receipt_invalid`) |
| 130 | Interrupted (Ctrl-C); the program and everything it started were stopped |
| 141 | Standard output was closed |

## Test

`tests/cli.rs` runs the real binary and validates every `--json` output and error against the schema the command prints; the schema is snapshot-tested. `tests/architecture.rs` checks the dependencies between the crates, and that only `ampoule-process` has `unsafe` code. `tests/documentation.rs` keeps the main README short and runs its golden path.

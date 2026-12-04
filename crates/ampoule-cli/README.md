# ampoule-cli

The `ampoule` command. It parses arguments, calls [`ampoule`](../ampoule/README.md) and [`ampoule-process`](../ampoule-process/README.md), and prints the answer. It holds no logic another caller would need. `ampoule --help` lists the commands and flags, and `ampoule schema` prints the shape of every `--json` output and every error code.

## Commands

| Command | Does |
|---|---|
| `ampoule run [--timeout D] -- PROGRAM [ARGS...]` | Runs the program under supervision, and reports its exit code, time and peak memory |
| `ampoule schema` | Prints the JSON Schema of every `--json` output |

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
| 2 | The request was wrong, such as a time limit with no unit |
| 130 | Interrupted (Ctrl-C); the program and everything it started were stopped |
| 141 | Standard output was closed |

## Test

`tests/cli.rs` runs the real binary and validates every `--json` output and error against the schema the command prints; the schema is snapshot-tested. `tests/architecture.rs` checks the dependencies between the crates, and that only `ampoule-process` has `unsafe` code. `tests/documentation.rs` keeps the main README short and runs its golden path.

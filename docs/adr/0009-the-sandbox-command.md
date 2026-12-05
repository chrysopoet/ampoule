---
number: 0009
title: "The sandbox command: ampoule sandbox run, its TOML policy, its workspace, its time limit, interruption and output"
type: piece
status: Approved
date: 2026-12-05
amends: [0005]
needs: [0005, 0006, 0008]
---
# ADR 0009: The sandbox command: ampoule sandbox run, its TOML policy, its workspace, its time limit, interruption and output

## Context

[ADR 0005](0005-the-command-sandbox.md) fixes the command's shape, its exit codes and its error codes. [ADR 0008](0008-the-sandbox-run-and-its-receipt.md) builds `Sandbox::run` and leaves the time limit to the command. Building the command needs more decisions: the policy file's format, where the workspace, the image and the runner come from, how the limit is enforced, what Ctrl-C does during a run, and what `--apply` does.

Two of these were settled with the owner on review of the first draft:

- **The policy file must be readable by a person,** so it is TOML and not JSON.
- **Locations come from workroom.** A project has a workspace, and each product keeps its data for it in `~/.chrysopoet/workspaces/<name>/<product>/` (workroom ADR 0001, in the workroom repository). Data that is not per project lives in `~/.chrysopoet/<product>/`, as the chrysopoet principles say. No environment variable is added for a location.

## Decision

### Command

`ampoule sandbox run --workspace DIR [--policy FILE] [--timeout D] [--apply] [--json] -- PROGRAM [ARGS...]`

- **`--workspace DIR`** is the project folder. The run copies it, and never changes it unless `--apply` is given. `DIR` must be inside a workspace: workroom locates the workspace of `DIR`, and a directory with none is refused with `no_workspace`, naming `workroom init`. The command never creates a workspace.
- **`--policy FILE`** is the policy, in TOML (below). Without it the policy is read from standard input. Input is never read from a terminal: with no `--policy` and standard input a terminal, the command stops with exit code 2 and names the flag.
- **`--timeout D`** is a time limit in the form `ampoule run` uses (`10s`, `5m`). Without it the command has no limit.
- **`--apply`** applies the copy's changes to `DIR` after the run; otherwise they are discarded. Applying refuses with `workspace_changed`, writing nothing, if a path the run touched changed meanwhile.
- **`--json`** prints one JSON document on standard output, and only that. Without it, the command's standard output is printed on standard output, and a report of the run (its exit, its changes, and whether they were applied) on standard error.

### Policy file

A TOML file, read by the library crate `ampoule-policy` (below), so any product can read the same file. Unknown keys are refused with `policy_invalid`.

```toml
# The guest's image, by the digest its build states (ADR 0006).
image_digest = "11bbe73835fa26b3f16876537589ae86ef22a83266741bccc143a9ed645cac94"
memory_mib = 512
cpus = 2

# The hosts the relay allows, and nothing else. Top-level keys come before the tables below.
hosts = ["crates.io", "static.crates.io"]

# Folders of the host the guest sees besides the workspace. Paths are absolute or start with ~/.
[[grants]]
host = "~/vendor"
guest = "/vendor"
access = "ro"        # or "rw"

# A secret, and the hosts it may be sent to. Its value is not in this file (see "The secret values").
[[secrets]]
name = "CRATES_TOKEN"
hosts = ["crates.io"]
```

- **The default** is nothing granted: no grants, no hosts, no secrets. `image_digest`, `memory_mib` and `cpus` are required.
- **Rules the core already holds** (a guest path is absolute and not `/work`, a grant's folder exists, a secret's hosts are allowed, a digest is 64 lowercase hex digits) are checked by `ampoule-sandbox` when the policy is turned into a request, so a file cannot pass a rule the library refuses.
- **The schema** is generated from the names and kinds the parser checks, and printed by `ampoule schema`. It is a JSON Schema 2020-12 document, as the chrysopoet rule for `schema` says.

### The secret values

A secret's value is not in the policy, and it is not in an environment variable. **Decided (owner, 2026-12-05): option A.** The value is a file in the workspace's ampoule folder, `~/.chrysopoet/workspaces/<name>/ampoule/secrets/<NAME>`, readable by its owner only, in the folder that workroom makes private to its owner. The file holds the value and nothing else. A run reads the files of the secrets its policy names, when it starts, and a missing file is `secret_missing`.

How secrets are stored in general is still open: option B, the system's keychain, is open in the questions below.

### Locations

| What | Where | Found by |
|---|---|---|
| The project's workspace | `~/.chrysopoet/workspaces/<name>/` | workroom locates it from `--workspace` |
| The copies a run works in | `~/.chrysopoet/workspaces/<name>/ampoule/copies/` | workroom `data_dir` for product `ampoule`, held for the run |
| The guest image | `~/.chrysopoet/ampoule/images/<digest>/rootfs` | the data rule (not per project) |
| The runner, `ampoule-krun-runner` | beside the `ampoule` binary | the binary's own path |

- **The image is not per project,** so every workspace shares it. `image/build` writes to the same folder. A missing image is `sandbox_unavailable`, and the message says to run `image/build`.
- **The runner is found beside the binary,** and not on the `PATH`, so a run uses the runner that was installed with it.
- **A run holds its workspace** for its whole length, as workroom's protocol says, so `workroom rename` and `workroom delete` refuse while it runs.
- **The copies are removed** when the run ends, unless `--apply` has already applied them.
- **No environment variable is read for a location.** `AMPOULE_IMAGES` and `AMPOULE_KRUN_RUNNER` of the first draft are removed.

### A new library crate for the policy: `ampoule-policy`

- It turns a TOML policy into a `Request` of `ampoule-sandbox`, and produces the schema. The CLI calls it, and so can any product.
- **Dependencies:** `serde` (with derive), `toml`, `serde_json` (already a workspace dependency), and `ampoule-sandbox`. `serde` and `toml` are new to the workspace, and are named here for approval.
- **The CLI holds no policy logic.** It reads the file, calls the crate, and prints.

### A new library crate for the locations: `ampoule-data`

- It answers the locations above: the copies folder of a workspace, the image folder, and the runner's path. It depends on `workroom` and `workroom-fs` by path, as ADR 0005 names path dependencies between products.
- Logic that another caller would need (where the copies are, where the image is) lives here, so the CLI only calls it.

### Time limit and interruption

- **The time limit is a port change.** `GuestCommand` gains `timeout: Option<Duration>`. The adapter stops the guest when the limit passes, and `Guest::exec` returns `GuestExit::TimedOut` with the output produced so far. The run then stops the guest and records the run as usual.
- **Ctrl-C during a run is an interruption.** `Request` gains an interrupt flag, which the command sets on Ctrl-C. The adapter checks it while the command runs and stops the guest when it is set; `Guest::exec` returns `GuestExit::Interrupted`. The copy is discarded, the relay is closed, the workspace is released, and the command exits 130.

### Output

The `--json` document has these parts, each versioned with the product:

- `outcome`: `exit` (`{"code": n}`, `{"signal": n}`, `{"timed_out": true}`, `{"interrupted": true}`, or `{"not_started": reason}`), `stdout` and `stderr` as UTF-8 text (invalid bytes replaced), and `truncated`.
- `changeset`: `added`, `changed`, `deleted`, each a list of relative paths.
- `receipt`: the receipt of [ADR 0008](0008-the-sandbox-run-and-its-receipt.md), with the same fields and no secret value.
- `applied`: whether `--apply` applied the changes.

### Exit codes

| Code | When |
|---|---|
| 0 | The run completed. The command's own exit code, its time limit and its signal are in the output, not in the exit code |
| 1 | A failure outside the request: the copy, the relay, the machine, a guest that was lost, or a start check that failed |
| 2 | The request was refused: usage, an invalid policy, a missing secret, no workspace, a missing image, `sandbox_unsupported`, `workspace_changed` on `--apply` |
| 130 | Interrupted |
| 141 | Standard output was closed |

### Errors

The codes of [ADR 0005](0005-the-command-sandbox.md) and [ADR 0007](0007-the-command-sandbox-as-built.md), plus `usage` (a bad command line), `no_workspace` (a directory with no workspace), and `secret_missing` (a policy names a secret with no value). Each is a row of one table, from which the code, the list `schema` prints and the test examples are generated. With `--json` an error is `{"error": {"code", "message"}}` on standard error.

### Criteria

- **Schema:** every `--json` output and every error of the command is validated against the schema the command prints, and the whole schema is snapshot-tested.
- **Policy:** the TOML file and the schema accept and refuse the same inputs (a test checks it), and a policy that the library refuses is refused from the file with the same code.
- **Time limit:** a command that sleeps past its limit is stopped at the limit (within a second on the developer's Mac), reports `timed_out`, and leaves no copy behind.
- **Interruption:** a Ctrl-C during a long command exits 130 within a second, with no copy and no guest left running, and the workspace is released.
- **Workspace:** a run holds its workspace, and `workroom delete` on it is refused while the run lasts.
- **Apply:** an `--apply` after a change in the project to a path the run touched writes nothing and exits 2.
- **Real machine (opt-in):** the command runs the end-to-end scenario of ADR 0008 from the command line, and its JSON output matches the receipt the library returns.

## Consequences

**Positive**
- The policy is a file a person can read and review, with a schema the product prints.
- No environment variable for a location, and the locations follow the workspace and data rules every product uses.
- The command is an adapter over `Sandbox::run`, `ampoule-policy` and `ampoule-data`, with no logic another caller would need.
- A running sandbox is protected from `workroom delete`, as the workspace protocol intends.

**Negative**
- Two new library crates and two new dependencies (`serde`, `toml`) to approve.
- The runner must be installed beside the binary, and its signing and distribution are still open (ADR 0004).
- The image is shared by every workspace, so removing a workspace never removes it.
- Output is buffered until the command ends, so a long command shows nothing until it finishes.

## Alternatives considered

- **Policy as JSON.** Rejected: a person reads and reviews the policy, and TOML is easier to read and to edit.
- **Policy as flags only.** Rejected: lists of grants, hosts and secrets do not fit a command line.
- **A location from an environment variable** (`AMPOULE_IMAGES`, `AMPOULE_KRUN_RUNNER`). Rejected: workroom and the data rules give each location, and a variable is a second place to set it.
- **The image in each workspace.** Rejected: an image is large and the same for every project, so each workspace would hold its own copy.
- **Apply by default.** Rejected: a run should not change the project unless asked.
- **Enforce the limit by killing the runner from outside.** Rejected: the guest would end without the run's cleanup, and the receipt would be lost.
- **Stream the command's output live.** Rejected for now: the port returns the outcome at the end. It can be added as a change to `Guest::exec`, with its own decision.

## Open questions

- **How secrets are stored in general: B, the system's keychain,** as the chrysopoet principles name for a secrets store. A is chosen for the sandbox's secrets; B would replace the lookup and amend this ADR. Not built; the owner decides when a second product needs secrets.
- **Live output** of a long command, as above.
- **The image check at run time**, as ADR 0006 leaves open.
- **Distribution of the runner,** which must be signed (ADR 0004).
- **Several folders in a workspace.** The copies folder assumes one workspace folder per project, as workroom has today.

---
number: 0027
title: "The sandbox session: many commands in one world, with live output"
type: piece
status: Approved
date: 2026-12-05
amends: [0008, 0019, 0021]
needs: [0005, 0008, 0009, 0019]
---
# ADR 0027: The sandbox session: many commands in one world, with live output

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 3 is the sandbox session of [ADR 0021](0021-what-ampoule-needs-next.md) A, as `ampoule vm session`, with live output (ADR 0023 T1, without its terminal) and ignored paths out of the review (R1). R1 changes what a changeset shows and applies, which is a decision of its own, so it gets the next ADR of its own; this ADR is the sandbox session and live output.

What the code does today (read 2026-12-05):

- `Sandbox::run` clones the workspace and the image, opens a relay, boots and checks a guest, runs one command, stops the guest and returns one changeset and one receipt. Each `Guest::exec` already opens its own connection to the agent, and the agent serves each connection on a thread of its own, so one guest can run many commands.
- The agent streams a command's output in frames (`Output`), but the host's `exec` keeps it until the command ends: nothing is seen before.
- **A defect for a sandbox session:** at a time limit or an interruption the host closes the command's connection, but the agent keeps waiting for the command, which keeps running. A run hides this, because its guest is stopped right after. In a sandbox session the command would go on beside the next one.

The field check (2026-12-05, from each project's documentation, not from use):

| Alternative | What it does | Against a sandbox session of ampoule |
|---|---|---|
| Docker Sandboxes (`sbx`, 2026, v0.54) | One microVM per agent, with its own Docker engine; `sbx exec` runs more commands in it; a host proxy injects credentials | The project is mounted read-write, or cloned with git ("clone mode"); there is no changeset of everything a sandbox session wrote, and no signed record. Needs Docker's account and CLI |
| E2B | Cloud sandboxes; `commands.run` with `on_stdout` and `on_stderr` callbacks for live output; files stay for the sandbox's life | Remote: the project leaves the machine. Live output by callback is the shape chosen here |
| Dagger container-use | Each agent gets a container and a git branch; review with `git diff`, merge with `cu merge` | Only what git tracks is reviewed; no release since 0.4.2 (August 2025) |

None gives a local sandbox session over a copy-on-write copy of the whole folder, reviewed as one changeset, with one signed receipt of every command and every network decision. That is the advantage this ADR keeps.

## Decision

### The library

- **`Sandbox::open(request) -> Session`** clones the workspace and the image, checks the image, opens the relay, and boots and checks the guest, as `run` did.
- **`Session::exec(command) -> GuestOutcome`** runs one command in the same guest over the same copy, so a command sees what the ones before it wrote. The relay's decisions accumulate. A command starts in `/work` unless it names another folder.
- **`Session::finish() -> Run`** stops the guest, closes the relay, removes the image's clone and returns one `Run`: the receipt and the workspace to apply or discard. **Dropping a sandbox session discards it**, as dropping a run does.
- **A failure ends the sandbox session.** An `exec` that fails with an error (a guest lost, a broken connection) discards the copies; every later `exec` and `finish` returns `guest_lost`. Changes that a lost guest may have left half-written are never offered for review. A command's own exit, its time limit and its interruption are outcomes, not failures: the sandbox session goes on.
- **`Sandbox::run(request, command)`** is `open`, one `exec`, `finish`, and returns the outcome with the run. `Request` no longer holds a command: the command, its time limit and its interruption flag are the `GuestCommand`'s.
- **Live output:** a `GuestCommand` may carry an `OutputSink`, called with each piece of output as it comes, with its stream (`Stream::Stdout` or `Stream::Stderr`). The outcome still holds the output up to `OUTPUT_LIMIT`; the sink gets all of it. The machine contract checks that the sink receives, in order, what the outcome holds.

### The agent

- **A command whose connection ends is stopped.** While a command runs, the agent watches its connection; when the host closes it, at a time limit or an interruption, the agent kills the command's process group. Nothing the host sends during a command is expected, so any sign on the connection ends the command. The watch costs nothing when the command ends first: it is woken at once. This fixes the defect above, and changes the image, whose digests are pinned again in `image/lock`.

### The receipt

- **A receipt lists its commands:** `commands`, each with its arguments and how it ended, in order. This replaces the one `exit` of [ADR 0008](0008-the-sandbox-run-and-its-receipt.md). The signed form's header becomes `ampoule-receipt-2` ([ADR 0019](0019-signed-receipts.md)), so a receipt of the old form does not verify as the new one. Breaking it is allowed before ampoule is public (chrysopoet principles 0006).

### The command

- **`ampoule vm session --workspace DIR --policy FILE [--init] [--apply]`** reads one command per line of standard input, as JSON (`argv`, and optional `dir`, `env`, `timeout_ms`), and writes one JSON object per line on standard output: `output` events as the command writes (with the command's number, its stream and the text), an `exited` event for each command, a `refused` event for a line that is not a command (the sandbox session goes on), and at the end of input a `finished` event with the changeset, the signed receipt and whether it was applied. Its output is always JSON. `ampoule schema` describes the line and every event.
- **The policy comes from `--policy` only,** since standard input carries the commands. [ADR 0026](0026-one-list-of-what-comes-next.md) item 4's default policy will make it optional.
- **Ctrl-C** stops the running command, discards the copy, and exits 130, as `vm run` does. `receipt verify` accepts the `finished` event, which holds the receipt and its signature.
- **`vm run` shows live output:** without `--json`, the command's output is written to ampoule's standard output and standard error as it comes. With `--json` nothing changes: the document holds the output.

### Criteria

| Criterion | How it is checked |
|---|---|
| A second command sees the first one's file | A consumer test with the fake machine, and a real-VM test |
| One changeset and one receipt hold every command's changes, decisions and exits | A consumer test |
| Ten commands in one sandbox session cost at most one boot plus their own time, plus 10% | Measured with ledgerbook on this machine: a sandbox session of ten commands against one run of one command and nine more commands' time |
| A command past its time limit is stopped in the guest, and the next command does not see it | A real-VM test |
| Ctrl-C and a failure leave no copy behind | A consumer test with the fake, and a CLI test |
| Live output arrives before the command ends | A real-VM test: the first line is received while the command still runs |

**Measured** (ledgerbook, measurement `sandbox-session`, 2026-12-05, this Mac, release build, the `small` workspace, ten runs per group, median and range in ms):

| Group | Median | Range |
|---|---|---|
| One `vm run` of `true` | 231 | 214–261 |
| A sandbox session of one `true` | 234 | 220–248 |
| A sandbox session of ten `true` | 240 | 221–275 |
| Ten `vm run`s of `true` | 2177 | 2110–2293 |

Ten commands cost one run and 0.7 ms for each further command, well inside the criterion, and 9× less than ten runs (`compare`: the spreads do not overlap). The first measurement of this piece found 31 ms for each further command: the agent's watch of the connection and the host's watch of the time limit each slept out their poll after a command ended. Both are now woken when the command ends (a pipe in the agent, an unpark on the host), which also took a run from 259 to 231 ms.

**Not verified:** the VM sandbox on Linux (item 2 of ADR 0026) and on Windows. The real-VM tests run on this Mac.

## Consequences

**Positive**
- An agent runs a whole task in one world, pays one boot, and its user reviews one diff with one receipt.
- A long command shows its progress; a stopped command no longer runs on in the guest.

**Negative**
- The receipt's form changes, and older receipts no longer verify.
- A guest lost during a sandbox session loses every command's changes, not only the last one's.
- The image's digest changes with the agent.

## Alternatives considered

- **Keeping what a lost guest left.** Rejected: a guest that ended in the middle of a write leaves files that no command finished, and a review cannot tell them apart.
- **Output only at the end of each command, in the `exited` event.** Rejected: a build of minutes shows nothing, which is the friction T1 names.
- **Base64 for output in events.** Rejected: a driver reads text; the text is UTF-8 with invalid bytes replaced, as `vm run --json` does, and a character split between two pieces is held back until it is whole.
- **A daemon that keeps sessions between invocations.** Rejected in [ADR 0021](0021-what-ampoule-needs-next.md), and still: the JSON-lines sandbox session needs none.
- **The `exit` field kept beside `commands`.** Rejected: one way to read how a run ended.

## Open questions

- None for this piece. Whether a terminal (the PTY of T1) is given to a command is [ADR 0026](0026-one-list-of-what-comes-next.md) item 11.

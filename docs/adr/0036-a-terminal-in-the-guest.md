---
number: 0036
title: "A terminal in the guest: ampoule vm shell"
type: piece
status: Approved
date: 2026-12-05
amends: [0005, 0027, 0030]
needs: [0005, 0027, 0030]
---
# ADR 0036: A terminal in the guest: ampoule vm shell

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 11 is W2, the whole agent in the guest, with "the harness stops asking", the PTY of [ADR 0023](0023-less-friction-for-an-agent-loop.md) T1, and the agent's runtime as a pack. A harness is an interactive program: it needs a terminal in the guest, which nothing gives today (a command has no terminal, [ADR 0030](0030-a-command-never-waits-for-input.md)). The terminal is the part of W2 that does not depend on which harness, so it is this ADR; the harness, its pack and its approvals are the next ADR, with the local model of item 12.

The field check (2026-12-05, from each project's documentation): Docker Sandboxes attaches the user's terminal to the agent in its microVM (`sbx run`, `sbx exec`); E2B gives a PTY over its API (`sandbox.pty`). Both give a terminal; neither gives one changeset and a signed receipt for what was done in it.

## Decision

- **The wire gains a terminal run.** `Terminal` is a `Run` with the window's rows and columns. Until the command ends, the host may send `Input` (bytes for the terminal) and `Resize` on the same connection; the agent answers with `Output` (the terminal's bytes, as standard output) and one `Exited`. Closing the connection stops the command, as for any run ([ADR 0027](0027-the-sandbox-session.md)).
- **The agent** opens a pseudo-terminal, starts the command in a session of its own with the terminal as its controlling terminal and its three streams, writes `Input` to it, applies `Resize` to it, and sends what it reads. A command given a terminal is outside ADR 0030's rule: it gets no non-interactive defaults, and `TERM` is the caller's.
- **The core:** `Guest::terminal` (the port) and `Session::terminal`, which takes the window's size and a channel of input and resize events, and records the command in the receipt like any other. The output goes to the command's `OutputSink`.
- **The command:** `ampoule vm shell --workspace DIR [--policy FILE] [--init] [--apply] [-- PROGRAM ARGS...]`, `sh` by default. It needs a terminal on standard input and standard output, else it refuses with `usage` and names `vm session`. It puts the terminal in raw mode, forwards keys and window size changes, restores the terminal when the program ends (also on an error), and then says the changes and whether they were applied on standard error, as `vm run` does. The raw mode is `rustix`'s, so the command has no `unsafe` code.

### Criteria

| Criterion | How it is checked |
|---|---|
| Input reaches a program on a terminal, its output comes back, and a resize is applied | The machine contract (fake and real VM) |
| The program has a controlling terminal (`tty` names one) and the caller's `TERM` | A real-VM test |
| `vm shell` refuses with no terminal, and names `vm session` | A CLI test |
| `vm shell` runs a program on a terminal and reports the changes | A real-VM CLI test that gives it a terminal through `script` |

**Not verified:** Linux and Windows hosts.

## Consequences

**Positive**
- An interactive program, such as a harness, runs in the guest with the user at its terminal, and its work is reviewed as one changeset with one receipt.

**Negative**
- A terminal run is one more kind of request for every machine adapter.
- Bytes typed into the terminal are the user's; they are not in the receipt.
- The agent changes, so the image does: it is now `5d11cb16`, and the release a run fetches it from ([ADR 0035](0035-the-image-fetched-on-first-use.md)) is named `image-5d11cb1654ba`, with the archive `image/build` writes.

## Alternatives considered

- **A terminal through `vm session`'s JSON lines.** Rejected for the user at a keyboard: raw keys and window sizes in JSON add nothing; a driver that needs a terminal can be given one by a later change.
- **ssh into the guest.** Rejected: the guest has no network device ([ADR 0004](0004-the-sandbox-mechanism.md)), and a daemon in the guest is more to check.

## Open questions

- None for this piece.

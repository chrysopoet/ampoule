---
number: 0025
title: "A workspace made on first use, through workroom"
type: decision
status: Approved
date: 2026-12-05
amends: [0009, 0023]
needs: [0009, 0022]
---
# ADR 0025: A workspace made on first use, through workroom

Approved by the owner on 2026-12-05.

## Context

[ADR 0009](0009-the-sandbox-command.md) says `vm run` never creates a workspace: a folder with none is refused with `no_workspace`, naming `workroom init`. So the first run in a new project stops. [ADR 0023](0023-less-friction-for-an-agent-loop.md) I3 proposes offering one instead. workroom ADR 0003 (in the workroom repository) gives a product what it needs for that: `propose`, `locate_or_create`, and `workroom-prompt`, the questions `workroom init` asks.

## Decision

- **workroom decides, ampoule calls it.** ampoule does not find a main directory, choose a name or word a question. `ampoule-data` calls workroom with what the command was given, and the command chooses only whether it may ask.
- **On a terminal,** `vm run` in a folder with no workspace asks workroom's questions (the main directory, when the repository root is not the folder, and the name), creates what the user chose, and says on standard error which workspace it made, for which directory. A terminal here is standard input and standard error both a terminal, as for every prompt; the policy then comes from `--policy`, since standard input is not read from a terminal ([ADR 0009](0009-the-sandbox-command.md)).
- **With no terminal,** `--init` creates the workspace workroom proposes (`locate_or_create`), and says so on standard error. Without `--init` the run is refused with `no_workspace`, as now, and the message names `--init` and `workroom init`. A script is never asked and never surprised.
- **Nothing is created for a request that would fail at once.** The policy is read before the workspace is looked for, so a missing policy is refused before a workspace is made.
- **A name other than the proposal** is given with `workroom init --name`; `vm run` has no `--name`.
- This replaces ADR 0009's "the command never creates a workspace", and ADR 0023's I3.

## Consequences

**Positive**
- The first run in a new project works on a terminal with no other command, and in a script with one flag.
- The questions, the main directory and the name are workroom's, the same as `workroom init`'s.

**Negative**
- A first run on a terminal asks one or two questions before it starts.
- The `--json` output does not say a workspace was made; standard error does.

## Alternatives considered

- **Create silently, also on a terminal.** Rejected: the main directory may not be the folder the user is in, which is the surprise workroom ADR 0003 removes.
- **Create with no flag, also in a script.** Rejected: a script that ran in the wrong folder would make a workspace nobody asked for.
- **Keep refusing, and name `workroom init`** (ADR 0009). Rejected: the friction ADR 0023 is about.

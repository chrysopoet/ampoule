---
number: 0030
title: "A command never waits for input: no terminal, and non-interactive defaults"
type: piece
status: Approved
date: 2026-12-05
amends: [0005, 0027]
needs: [0005, 0027]
---
# ADR 0030: A command never waits for input: no terminal, and non-interactive defaults

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 5 is [ADR 0023](0023-less-friction-for-an-agent-loop.md) T2: the guest sets non-interactive defaults (`CI=1`, `GIT_PAGER=cat`, `PAGER=cat`, `EDITOR=true`, `GIT_TERMINAL_PROMPT=0`) and closes standard input, so a command in a sandbox session never waits for input until its time limit.

What a real guest does today (checked 2026-12-05 with `vm session` on the `rust` image):

- Standard input is already empty (`/dev/null`): `read x` ends at once with status 1.
- **A defect:** every command is in the guest's first session, whose controlling terminal is the console (`ps` shows `SID 1`, `TT 229,0`). `cat /dev/tty` waits until its time limit (5 s in the check), and so would a program that asks on the terminal for a password or a confirmation.
- The environment has `TERM=linux` and none of the defaults above, so `git log` would start a pager, and `git commit` an editor.

## Decision

- **Each command starts in a session of its own** (`setsid`), so it has no controlling terminal: opening `/dev/tty` fails at once (`ENXIO`), and a program that would ask there fails with its own error. The session is also the command's process group, so stopping the group at its end, a time limit or a hang-up is unchanged ([ADR 0027](0027-the-sandbox-session.md)). This changes the agent, and the image digests are pinned again.
- **The core gives every command the non-interactive defaults,** under the command's own variables, which win: `CI=1`, `GIT_PAGER=cat`, `PAGER=cat`, `EDITOR=true`, `GIT_TERMINAL_PROMPT=0`, and `TERM=dumb`, since there is no terminal. They are one table in `ampoule-sandbox` (`NON_INTERACTIVE`), so every machine adapter gets the same.
- **A command that still wants input ends with its own exit**, at once, and that exit is its outcome. No outcome of its own is added: the agent cannot tell a program that failed for want of input from one that failed otherwise, and a guess would be wrong (the coding style principles: an adapter does not guess a cause the program did not state).
- A terminal for an interactive tool is the PTY of [ADR 0026](0026-one-list-of-what-comes-next.md) item 11; a command given one is outside this rule.

### Criteria

| Criterion | How it is checked |
|---|---|
| `cat /dev/tty` and `read` end at once, not at their limit | A real-VM test on the base image. Neither image holds git yet, so git's pager, editor and prompt are covered by the variables, not run |
| Every command has the defaults, and its own variables win | A consumer test with the fake, and a real-VM test |

**Not verified:** Linux and Windows behaviour, as for ADR 0027.

## Consequences

**Positive**
- A sandbox session never stalls on a question nobody can answer; it fails in milliseconds with the program's own message.

**Negative**
- A program that behaves differently with `CI=1` (fewer colours, no progress bars, sometimes stricter checks) does so in the sandbox. A command that needs otherwise sets the variable itself.
- The image digests change.

## Alternatives considered

- **Detecting a read of standard input and reporting it as its own outcome.** Rejected: standard input is already empty, so a read sees its end at once; what is left is the terminal, which `setsid` removes.
- **Setting the defaults in the image's `vinit`.** Rejected: the rule would live in a shell script in the image, not in the core with its tests, and each adapter would have to repeat it.
- **Keeping `TERM=linux`.** Rejected: there is no terminal, and escape codes would end up in the output.

## Open questions

- None for this piece.

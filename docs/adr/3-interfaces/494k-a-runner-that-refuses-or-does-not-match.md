+++
id = "494k"
title = "Runner refusals have their own error"
date = 2026-12-08
needs = ["cz6e"]
amends = []
supersedes = []

[[claims]]
id = "c1"
text = "A runner that refuses its command line is named with its exit code"
check = "test crates/ampoule-krun/tests/unavailable.rs::a_runner_that_refuses_its_command_line_is_named_with_its_exit_code"

[[claims]]
id = "c2"
text = "Every error code has an example that returns its code"
check = "test crates/ampoule-cli/src/error.rs::every_example_returns_its_row_code"
+++
# ADR 494k: Runner refusals have their own error

## Context

The machine adapter starts each guest in a runner process, `ampoule-krun-runner`, and tells it what to do on its command line. The runner is a binary of its own, built and signed apart from the library that starts it, so a host can run a runner built from other source than itself.

When that happens, the runner may not know a flag the library sends. It exits with `EXIT_USAGE` (2) and the library reports `guest_lost`, with the text "the runner ended with Some(2) before the agent answered". The cause is a stale runner, and nothing in the error says so: a caller reads a lost guest, and the exit code is printed as Rust Debug output. This was seen on 2026-12-08, when a runner built before the `--overlay` flag was started by a host built after it.

Today only exit code 3 (no libkrun) has its own error. Every other exit of the runner before the agent answers is a lost guest.

## Decision

- **A runner that exits with `EXIT_USAGE` before the agent answers is its own error,** `runner_refused`. It carries the exit code and the runner's last words as detail. A caller decides on the code `runner_refused`, never on the words.
- **The host tells the runner its protocol number first,** as `--protocol N`, the first argument of every start. The number is a constant of `ampoule-krun`, raised by any change to the command line that an older runner would not accept.
- **A runner that gets another number exits with a new `EXIT_PROTOCOL` (5),** and prints the number it has. The host reports it as its own error, `runner_mismatch`, with the number it sent and the number the runner has, as fields.
- **A runner built before this decision does not know `--protocol`,** so it exits with 2 and is reported as `runner_refused`. Both errors say the same to a caller: the runner is not the one this library was built with. They stay two codes because only the second can name the numbers.
- **The exit code is data, not Debug text.** The message prints `2`, and `None` as "a signal".
- **Both codes are rows of the error table,** so `schema` lists them and the tests have their examples (the error codes come from one table). The runner's help names `--protocol` and its exit codes.
- **Tests use a fake runner** that refuses, reports another protocol number, or does not know the flag, so each outcome is tested without a real microVM.

## Consequences

**Positive**

- A stale runner is named as one, in both the error and its code. It is no longer reported as a lost guest.
- No extra process is started: the check is the first argument of the real start.
- Nothing changes in sequester, which only reports the exit code as data.

**Negative**

- The protocol number is kept by hand: a change to the command line that forgets to raise it is not caught as a mismatch. A test that records the rendered command line of a fixed world, as a snapshot, makes such a change show in review.
- Two new error codes in the interface. Backwards compatibility is not a requirement for now, so this is not a breaking-change concern.

## Alternatives considered

- **Only name the exit code (no protocol number).** Smaller, but a runner that is newer than the host, or that fails for another reason with code 2, is not told apart from a stale one, and no numbers are given.
- **A separate `--version` call before each start.** Gives the same answer for one more process per start, which is slower on the path of every guest.
- **One binary: the host runs itself in runner mode.** This removes the mismatch, but on macOS the host would need the hypervisor entitlement ([ampoule-krun README](../../../crates/ampoule-krun/README.md)), so every product that uses ampoule would be signed with it and would hold more access than it needs. The host would also have to call a start hook before anything else, and a host that forgets it would start itself as a runner. It is better decided with how the product is distributed, in its own ADR, if one binary per product is wanted there.
- **Look for the stale flag in the runner's text.** Rejected by the coding style: a decision is never made on another program's words.

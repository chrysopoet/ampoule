---
number: 0001
title: "ampoule: a sandbox, built on a process supervisor that other products use first"
type: decision
status: Approved
date: 2026-12-04
amends: []
needs: []
---
# ADR 0001: ampoule: a sandbox, built on a process supervisor that other products use first

## Context

ampoule runs a command so that it reaches only the files and the network its caller grants. Before a program can be confined, it has to be started, timed, watched and stopped, together with every process it starts. That part, the supervisor, is needed by more than the sandbox:

- **A measurement product** starts commands with a time limit, and services that live for a few runs. It needs the exit, the time and the peak memory, and no process left behind. It has this code today, in its own process crate: process groups on Unix, job objects on Windows, peak memory, the macOS footprint, a stop that escalates from SIGTERM to SIGKILL, and interruption (about 1,300 lines with their tests). It is the only code there with `unsafe`.
- **An inference driver** will start an engine that lives for many requests, read its memory while it runs, check that it is still alive, and read its last output when it dies.
- **The sandbox** needs the same start, wait and stop, with a confinement added to the start.

A copy in each product would write the platform code, the riskiest part, three times. Organisation ADR 0001 says that a crate two products would share becomes a product, or each keeps its own copy. The supervisor alone has little value for a user: a time limit and a peak memory figure are already given by `timeout` and `time`. The sandbox has value alone, and the supervisor is its base.

The measurement product decided, in its own ADR, that process supervision lives in the core of ampoule and that it depends on that core and never on a sandbox.

## Decision

**Stage:** incubating, from the day this ADR is approved. Until then the product has not started.

### What it is

- **ampoule runs a program under supervision, and, later, in a sandbox.** It starts a program, waits for it with a limit, watches it while it runs, and stops it and everything it started. A sandbox adds a confinement to that start ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)).
- **The supervisor is built first,** so another product can depend on it before the sandbox exists. The sandbox follows in its own pieces.
- **The supervisor holds no sandbox.** A product that needs supervision only takes the core and the process adapter, and never a sandbox's dependencies.
- **ampoule decides nothing about access.** What a program may touch is decided by the caller's access policy. ampoule enforces what it is given.
- **Tier 0.** It depends on no other product, and every product may depend on it, so it is public before any product that uses it.

### The supervisor

- **A start is a command line,** started directly with no shell, in its own process group (Unix) or job object (Windows), with empty standard input. The caller may set the working folder and change the environment. The environment is inherited unless the caller clears it.
- **Output goes to a file, never to a pipe,** so a process that still holds it cannot hold the caller. The caller gets a command's standard output when it ends, and the last part of a program's standard error, bounded in size, at any time. How the bound is kept is decided with the piece.
- **Two shapes of start:**
  - `execute`: a command that runs to its end, with an optional time limit. It returns the exit code (none for a signal or the limit), the time, whether the limit was reached, the standard output, and the peak memory.
  - `start`: a program that keeps running, such as a server. It returns a handle that reports whether the program still runs (`state`), its memory now (`memory`), and its last standard error (`tail`). `stop` stops it and returns the peak memory. Dropping the handle stops it too, so no path forgets to.
- **Every process ends with its start.** When a command ends, what it left running is stopped. A time limit or a stop ends the whole group. On Unix a stop sends SIGTERM to the group and, when the first process has ended or a grace time has passed, SIGKILL to what remains. The caller may set the grace time. On Windows the job is ended.
- **Readiness is waited for, but not tested, by ampoule.** `wait_ready` polls a probe that the caller gives, at a fixed interval, until the probe answers yes, the program exits, or a limit passes. ampoule has no HTTP client: a probe that asks a URL is the caller's.
- **Memory** is the peak resident memory of the program's own process on every system, and, on macOS, also the peak physical footprint, which counts the GPU memory it held. A reading while it runs is resident memory now. A figure that a system cannot give is absent, never zero.
- **Interruption.** The caller passes a flag that it sets on Ctrl-C. A wait ends, the group is stopped, and the call returns an interruption.

### Interface

- **Core, `ampoule`:** the domain types (a start, an execution, a service's state, a memory reading), the `Program` port with `execute` and `start`, the `Service` handle, `wait_ready` and its `Probe` port, and the errors. It depends on nothing.
- **Errors** are cases a caller can match: the program could not be started (not found, not allowed to run, or another reason, with the system's error as its source), interrupted, and a failure of the machine. A time limit or a non-zero exit is not an error: it is part of the execution. They say what happened and carry no flag or command.
- **The command** is `ampoule run [--timeout D] [--json] -- PROGRAM [ARGS...]`. It runs the program under supervision and prints the exit, the time and the peak memory, and with `--json` the shape that `ampoule schema` prints. It follows the project's command-line rules. The sandbox adds flags to the same `run` later.

### Crates

Named under organisation ADR 0001.

| Crate | Is | Depends on |
|---|---|---|
| `ampoule` | The core: types, the `Program` and `Probe` ports, `wait_ready`, errors | nothing |
| `ampoule-process` | The adapter of `Program` on the machine: process groups, job objects, memory, the footprint, output files. The only crate with `unsafe` | `ampoule` |
| `ampoule-cli` | The `ampoule` command, an adapter that holds no logic another caller would need | `ampoule`, `ampoule-process` |
| `ampoule-testkit` | A fake `Program` that can fail on demand (cannot start, crash, hang, refuse to stop), and the contract that every `Program` passes | `ampoule` |
| `ampoule-consumer` | No code: tests that use only the library crates, as another product would | none (its tests use the library crates) |

- **The sandbox crates** are added with their pieces, each its own crate, so a user of the supervisor never builds one.
- **Every library crate** has `#![warn(missing_docs)]`.
- **A test of the dependencies** fails on one a crate must not have, as in the other products.
- **The code starts from the measurement product's process crate,** which is moved here, not copied. That product switches to ampoule and deletes its own in the same change, so two implementations do not live on. What only it needs, such as reading a run from the output, stays with it.

### Criteria

Set before the work, as organisation 0007-product-development.md requires.

- **Behaviour (supervisor):**
  - The contract tests pass against the fake and against `ampoule-process`. They cover: a command's exit, time and output; a program that cannot start; a time limit that stops the whole group; a process left running by a command is stopped; a service's state, memory now, tail and peak at stop; the escalation from SIGTERM to SIGKILL; a dropped handle stops the service; `wait_ready` for a probe that answers, a program that exits first, and a limit; and interruption.
  - Every test of processes that the measurement product has today passes against `ampoule-process`, and that product's process code is deleted.
  - On macOS, a service that holds 100 MiB reports at least that footprint.
- **Behaviour (sandbox):** set in the ADRs of its pieces ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)).
- **Publish:**
  - It meets organisation 0006-compatibility.md.
  - Its API has not changed while the chrysopoet products were its only users.
  - The repository is checked for secrets and internal paths, and the name is checked again on crates.io, Homebrew and `chrysopoet/`.

### How the repositories work together

Each product that uses ampoule depends on it through a path dependency while they are developed side by side, and through a git tag once it is stable. It uses the core and the process adapter, and adds a sandbox adapter only if it confines what it starts.

### Supported systems and tests

- **macOS, Linux and Windows.** The supervisor works on all three. Windows is built and linted in a container, and its tests are not run, so Windows behaviour is not verified, as the project's compatibility principle states.
- **It drives no inference engine,** so the runtimes do not apply. An inference driver starts its engines through ampoule, but ampoule knows nothing of them.
- **Tests.** Every supervisor test needs only the machine, and none needs a model or the internet, so all of them are in CI and in the local 5-minute group. Tests of process groups, escalation and interruption run on Unix. Tests that read the footprint run on macOS only.

## Consequences

**Positive**
- The platform code that starts and stops processes is written once, for every product.
- A product that needs only supervision takes it without a sandbox.
- The sandbox is built on a supervisor that is already used and tested.

**Negative**
- Until the sandbox exists, ampoule's value alone is small: `ampoule run` gives a time limit, a whole-tree stop and the peak memory, which `timeout` and `time` give in part.
- Every product that starts processes depends on ampoule, and ampoule has to be public first.
- The measurement product changes in the same change that moves its process code here.

## Alternatives considered

- **A process crate shared between products, with no product around it.** No repository or stage to keep, but organisation ADR 0001 gives no home for it, it has no owner, and it has no value alone. Rejected.
- **A product of its own for the supervisor.** It would need value alone, and a supervisor that restarts, schedules and hot-swaps programs is a daemon none of the products needs. Rejected.
- **Each product keeps its own copy.** The platform code, with its `unsafe`, would be written and tested three times, and would drift. Rejected.
- **The supervisor stays in the measurement product, and others depend on it.** An inference driver would depend on a measurement product for starting its engine. Rejected.
- **No command until the sandbox exists.** A product works on its own, and the command gives the golden path and its smoke test from the start. Rejected.
- **Readiness checked by ampoule over HTTP.** ampoule would carry an HTTP client that a command-only user never needs, and would know one way of being ready. Rejected: the probe is the caller's.
- **Restart policies, hooks before a start and after an exit, dependency ordering between programs, resource quotas, and a hand-over to a replacement program.** They belong to a long-running supervisor daemon, which no product needs. A restart, if a product needs one, is that product's decision. Not adopted.

## Open questions

- **How the standard error tail is kept bounded** for a program that runs for hours. Decided with the piece.
- **A graceful stop on Windows.** The job is ended at once.
- **A process that leaves its group,** for example with `setsid`. Linux can follow it with a cgroup or a subreaper; macOS has no sure way. Decided when a product needs it, and documented as a platform difference until then.
- **A parent that is killed outright** cannot stop its programs. Linux can ask for its children to be signalled when it dies; not used yet.

---
number: 0021
title: "What ampoule needs next: a sandbox session of many commands in one world, a default policy, and the work that needs the owner or other machines"
type: deferred
status: Approved
date: 2026-12-05
amends: []
needs: [0004, 0005, 0009, 0017, 0018]
---
# ADR 0021: What ampoule needs next: a sandbox session of many commands in one world, a default policy, and the work that needs the owner or other machines

## Context

ADRs 0001 to 0020 are built: the supervisor; the command sandbox (a libkrun microVM over a copy-on-write workspace, a relay for the network with placeholders for secrets, HTTPS for bound hosts, a changeset and a signed receipt for each run, a checked clone of a pinned image for each run, a `rust` image); and the engine sandbox on macOS (App Sandbox helpers) and Linux (Landlock and seccomp). Every criterion of ADR 0005 is measured on the product and met.

The organisation's plan and its positioning note were read against that (`docs/design/chrysopoet_plan.md` and `docs/design/positioning.md` in the organisation's repository, 2026-12-05). What they ask of ampoule that is not built:

1. **A sandbox for each sandbox session.** The positioning note names "a command sandbox for each session" as the outside view's third project, and gives the changes model as its main benefit for a user: reads inside the world need no approval, and **writes are reviewed once, as a diff, at the end**. Today a run is one command in a VM of its own ([ADR 0004](0004-the-sandbox-mechanism.md)): an agent that runs forty commands boots forty guests (153 ms each, [ADR 0013](0013-the-command-sandbox-against-its-criteria.md)) and gets forty changesets, each against a fresh copy, so a command never sees what the one before it wrote.
2. **A golden path with no policy file.** The plan's standalone example is a single line (`ampoule run --read ./src --write ./out --no-network -- <command>`). Today `sandbox run` (`vm run` after ADR 0022) needs a policy file or a policy on standard input, and the policy needs an image digest.
3. **The plan's facts about ampoule are out of date** (its row says the sandbox is not started), and its decision 19 (copy-on-write sandboxes in v1) was settled by ADR 0004, which made the changes model the mechanism.
4. **What this machine cannot do:** the sandbox on Linux is built and linted, not run, because the containers here have no KVM; Windows waits for a libkrun release with its Windows backend, and for a Windows machine; a downloaded build needs a Developer ID; the x86-64 images need an x86-64 machine; the engine sandbox's GPU grants on Linux need a GPU host.

## Decision

Approved by the owner on 2026-12-05 as the list of what comes next, in the recommended order: A, then B, then C. D waits for the owner and for other machines, and E for a caller. Each piece gets its own ADR before it is built. Command names follow [ADR 0022](0022-the-vm-and-the-native-sandbox.md).

### A. A sandbox session: many commands in one world (recommended first)

- **`Sandbox::open(request) -> Session`:** clones the workspace and the image, opens the relay and boots the guest once, as `run` does today.
- **`Session::exec(command) -> GuestOutcome`:** runs one command in the same guest, over the same copy, so each command sees what the ones before it wrote. The relay's decisions accumulate.
- **`Session::finish() -> Run`:** stops the guest, closes the relay, and returns one changeset and one signed receipt for the whole sandbox session, which the caller applies or discards, as for a run today. Dropping a sandbox session discards it. `Sandbox::run` becomes `open`, one `exec`, `finish`.
- **The command:** `ampoule vm sandbox session --workspace DIR [--policy FILE]` reads commands as JSON lines on standard input and writes each outcome as a JSON line, then the run's document at the end of input. A script or another product drives it without a daemon.
- **Criteria:** a second command sees the first one's file; one changeset and one receipt hold every command's changes and decisions; ten commands in one sandbox session cost at most the boot once plus ten commands' own time; Ctrl-C and a time limit end the sandbox session cleanly, as for a run.

### B. A default policy, so the golden path needs no file

- **With no `--policy` and standard input a terminal,** `vm run` uses the default policy of [ADR 0005](0005-the-command-sandbox.md): the workspace read-write, nothing else, no host, and the `base` image whose digest this build of ampoule was made with (from `image/lock`).
- **Not flags for grants and hosts.** A second way to write a policy would break the rule of one way to do one job; the file stays the one place grants are written.
- **The golden path** becomes `ampoule vm run --workspace . -- make test`, and the main README shows it.

### C. Bring the organisation's plan up to date (an organisation change, not this repository's)

- Ampoule's row: the sandbox and the engine sandbox are built; the stage stays incubating.
- Step 15: the sandbox is built; the next product of the step is `firebox`, which uses the core for engines and the `Confiner` port for their sandbox.
- Decision 19: settled, copy-on-write sandboxes are in v1 (ADR 0004); section 8's "not in v1" loses them.

### D. What needs the owner, or a machine this one is not

| Work | Needs |
|---|---|
| The command sandbox run on Linux (KVM), so Linux is verified, not only built | A Linux machine with KVM, reached over SSH, or a CI runner with nested virtualisation (a decision of its own, ADR 0004) |
| Commands on Windows | A libkrun release with its Windows backend, and a Windows x86-64 machine with the Windows Hypervisor Platform (ADR 0004) |
| The engine sandbox on Windows | Its ADR (AppContainer with a job object is the candidate, ADR 0002), and the same Windows machine |
| Distribution | A Developer ID and notarisation, or an install path with no quarantine (ADR 0004) |
| The x86-64 images | An x86-64 machine to pin their packages and digests (ADR 0006, ADR 0014) |
| The engine sandbox's GPU grants on Linux | A Linux host with a GPU (ADR 0018) |
| Secrets and the receipt key in the system's keychain | The owner's decision on the secrets store (ADR 0009, ADR 0019) |

### E. Smaller pieces, when a caller needs them

- Live output of a long command (ADR 0009's open question), which a sandbox session would use first.
- More image variants (Node, Python), when a benchmark's tasks need them (ADR 0014).
- Removing a large copy in the background (ADR 0016's open question).
- Chunked request bodies over inspected HTTPS (ADR 0020's open question).

## Consequences

**If A and B are chosen**
- An agent runs a whole task in one world, pays one boot, and its user reviews one diff, which is the benefit the positioning note names.
- The sandbox can be tried with one line and no file.
- The run's receipt covers a sandbox session, so its form gains a list of commands; the receipt's version changes, which is allowed before ampoule is public (chrysopoet principles 0006).

**If none is chosen**
- ampoule stays a one-command sandbox, and an agent built on it boots a guest for every command.

## Alternatives considered

- **A warm pool of booted guests instead of sessions.** ADR 0004 rejected it: an idle guest holds its memory, and it does not give one diff for many commands.
- **A daemon that keeps sessions between invocations of the command.** It would let a shell call `ampoule` once per command. Rejected for now: a long-lived process to manage, and the JSON-lines sandbox session gives scripts the same with none.
- **Flags for grants and hosts** (the plan's example). Rejected: a second way to write a policy (B).

## Open questions

- **Which of A to E to build, and in which order** (the owner's). The recommendation is A, then B, then C.
- **For D:** whether a Linux machine with KVM, a Windows machine, and a Developer ID will be available, and when.

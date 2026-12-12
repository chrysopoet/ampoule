---
number: 0009
title: "The install world of potion"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0001]
---
# ADR 0009: The install world of potion

## Context

potion builds packs from their installers (potion ADR 0001, in its repository). The installer runs in an install world: a confined world whose network reaches only the installer's hosts, and whose changes are given back to the caller. potion defines that as a port, `InstallWorld`, and depends on no sandbox. The first install world is this sandbox's VM sandbox, as the owner's phase instruction names it.

This sandbox already runs a command in a VM over a folder, with its network limited to a policy's `hosts` (ADRs 0048, 0049), and gives back the changes to the folder it was given (`Run::apply`). What it lacks is a way for another product to use it as a world without its command, which ADR 0001 composes for the command and for other products: `ampoule-vm`.

The checks of 2026-12-10 and the measurements of the first install are in [the evidence](../evidence/0009-the-install-world-of-potion.md).

## Decision

1. **A new adapter crate, `ampoule-install`,** implements potion's `InstallWorld` on `ampoule-vm`. It is an adapter of the VM sandbox for potion: the only crate that uses both. The command does not use it. Nothing in ampoule depends on it.
2. **A run of a plan is one VM session:**
   - the folder the caller gives is made a workspace, as the command's `--init` makes one (`locate_or_create_workspace`);
   - the policy is the default one for the host's architecture, with its `hosts` set to the plan's hosts, and no other grant, secret, socket or port;
   - the plan's program runs with a time limit, the one the caller set;
   - a run that exits 0 has its changes applied to the folder. A run that did not exit 0 applies nothing.
3. **Errors are mapped to potion's identities from data, never from text:**
   - a request the policy refused (a receipt decision with `allowed` false) is `Refused`;
   - a run stopped at its time limit is `TimedOut`;
   - an exit code is `Failed { exit }`, and a signal is `Failed` with `128 + signal`;
   - a run that could not start, the interrupt, or a failure of the VM is `Unavailable`, with the sandbox's own message as detail.
4. **The architecture of a plan must be the host's.** The guest is the host's architecture; a plan for another is `Unavailable`, with no cross-architecture run.
5. **The adapter holds no pack logic.** Which hosts, which program and which version are potion's (the installer's plan). The adapter decides only how the sandbox runs it.

## Consequences

**Positive**
- potion packs are installed by their own installers, in a world that reaches only their hosts, with no catalog in ampoule.
- ampoule's command is unchanged; the VM sandbox's composition is used by a second product without a second copy of its rules.

**Negative**
- A pack's first install needs the network and minutes (see the evidence); a cached pack needs neither.
- The adapter is Unix-only, as the VM sandbox is.
- **Recorded gap, not proven:** a test helper writes a program's input, and a program that refuses before it reads closes the pipe first. The helper now ignores that one broken-pipe error. No test fails without this, because the race does not reproduce on demand. It was seen once, on Linux, under crosscheck.
- **Not built:** the potion install example's `error` field (potion ADR 0001 defers it to this adapter). Its example source is not on `main`.

## Alternatives considered

- **Put the adapter in ampoule-vm.** Simpler, but ampoule-vm would then depend on potion. Rejected: the adapter is one more consumer of the composition, as a separate crate.
- **Make the command the install world.** potion would then run `ampoule vm run` and parse its text. Rejected: a library uses another library, not a command's output (general compatibility principle).

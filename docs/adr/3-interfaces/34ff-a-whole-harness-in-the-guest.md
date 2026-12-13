+++
id = "34ff"
title = "A whole harness in the guest"
date = 2026-12-06
needs = ["cz6e"]
amends = []
supersedes = []

[[claims]]
id = "c1"
text = "A program from a read-only grant runs in the guest and writes only to the workspace"
check = "test crates/ampoule-cli/tests/cli.rs::a_program_from_a_read_only_grant_runs_in_the_guest_and_writes_only_to_the_workspace"
+++
# ADR 34ff: A whole harness in the guest

This replaces the first text of this ADR, merged in PR #47 as an approved decision to ship Crush as a pack. The owner does not approve that text: ampoule is the sandbox and provides no harness. It is proposed again, for the owner's approval.

## Context

An agent harness is a program that talks to a model and acts on files and commands, such as Crush, opencode or Codex CLI. The owner chose to run the whole harness in the guest, and a local model first (plan step 11, choices 3.1.9, 3.1.10 and 3.1.16). A harness is a product of its own. ampoule's job is to be the best sandbox for a harness in general, not to contain one.

On a host, a harness asks its user before each file write, command or request, or it is routed to the sandbox tool by tool; what it forgets to route, it does on the real project. In the guest every tool of the harness runs inside the boundary, whatever tools it has or gains, so the question per action adds friction and no safety.

## Decision

- **ampoule has no harness.** No harness is in its catalog, its scripts, its documents or its tests. Which harness to use, how it is obtained, configured and started, and what it needs from a model server are decisions of the harness product, in its own ADRs.
- **The whole harness runs in the guest,** as any other program does. The harness's own approvals are not ampoule's concern: what leaves the world is decided by the policy before and by the changeset after.
- **What ampoule provides for any harness**, all of it already built:

| The harness needs | ampoule provides | Decided in |
|---|---|---|
| To be in the guest | A read-only grant of the folder that holds it, at a guest path of the policy's choice; no pack, no catalog entry. A toolchain pack, for a harness that needs a runtime such as Node | [0003](../1-product/cz6e-ampoule-product.md), [0027](../1-product/cz6e-ampoule-product.md) |
| A local model | A granted host port, reached at the guest's own `127.0.0.1`, which no proxy port clashes with | [0030](../1-product/cz6e-ampoule-product.md), [0033](../1-product/cz6e-ampoule-product.md) |
| A remote model | The relay to named hosts, with the key replaced by a placeholder, so the key is never in the guest | [0003](../1-product/cz6e-ampoule-product.md) |
| A place to work | A copy of the project at `/work`; its own configuration and data in the guest's `/root` and `/tmp`, which are not in the changeset | [0003](../1-product/cz6e-ampoule-product.md) |
| To be reviewed | One changeset and one signed receipt for the whole sandbox session; a request to any host the policy does not allow is refused and recorded | [0016](../1-product/cz6e-ampoule-product.md), [0021](../1-product/cz6e-ampoule-product.md), [0025](../1-product/cz6e-ampoule-product.md) |

- **The test of what ampoule provides uses a generic program,** a shell script from a read-only grant: it runs in the guest, writes to `/work` and to `/tmp`, only `/work` is in the changeset, and the granted folder cannot be written. The granted port has its own real-VM test ([ADR cz6e](../1-product/cz6e-ampoule-product.md)).

### Criteria

| Criterion | How it is checked |
|---|---|
| A program from a read-only grant runs in the guest, with no pack | The real-VM test `a_program_from_a_read_only_grant_runs_in_the_guest_and_writes_only_to_the_workspace` |
| What it wrote to the workspace is in the changeset; what it wrote elsewhere in the guest is not | The same test |
| The granted folder is not writable | The same test |
| A granted host port is reached from the guest | The real-VM test of [ADR cz6e](../1-product/cz6e-ampoule-product.md) |
| ampoule names no harness | A search of the repository for the harnesses' names finds only this ADR's evidence |

### Evidence that a whole harness works in the guest

A harness was run in the guest once, with several model servers, to check that the approach works. The runs, their times, what they showed about the sandbox, and what they do not show are in [the evidence](../../evidence/2026-12-06-34ff-a-whole-harness-in-the-guest.toml). Findings about individual harnesses belong to the harness products' own records.

**Not verified:** Linux and Windows hosts; x86-64.

## Consequences

**Positive**
- Any harness runs in the guest with no change to ampoule, and no harness's release has to be followed in ampoule's catalog.
- ampoule stays one product with one job, and a harness product uses it as a component.

**Negative**
- ampoule does not make a harness easy to start: the user, or the harness product, prepares the folder, the configuration and the policy.
- A harness's background requests show up as a denial with a policy line to add. The line is the right answer for a host the user wants, and the wrong one for a harness's own check for updates; ampoule cannot tell them apart.

## Alternatives considered

- **A harness in ampoule's catalog, as a pack** (the first text of this ADR). Rejected: ampoule is the sandbox only, and a catalog line per harness would tie it to each harness's releases, licence and way of being run.
- **The agent on the host and each of its commands in the guest.** Rejected by the owner (plan 3.1.9): safety would depend on every tool of the harness being routed into the sandbox.
- **A command that writes a harness's configuration** (`ampoule vm agent`). Rejected: configuring a harness is the harness product's job.

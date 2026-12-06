---
number: 0038
title: "A whole harness in the guest: ampoule is the sandbox, and a harness is a program it runs"
type: decision
status: Approved
date: 2026-12-06
amends: []
needs: [0005, 0019, 0034, 0037]
---
# ADR 0038: A whole harness in the guest: ampoule is the sandbox, and a harness is a program it runs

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
| To be in the guest | A read-only grant of the folder that holds it, at a guest path of the policy's choice; no pack, no catalog entry. A toolchain pack, for a harness that needs a runtime such as Node | [0005](0005-the-command-sandbox.md), [0030](0030-toolchain-packs-as-built.md) |
| A local model | A granted host port, reached at the guest's own `127.0.0.1`, which no proxy port clashes with | [0034](0034-a-host-port-as-a-grant.md), [0037](0037-the-proxy-port-as-a-setting.md) |
| A remote model | The relay to named hosts, with the key replaced by a placeholder, so the key is never in the guest | [0005](0005-the-command-sandbox.md) |
| A place to work | A copy of the project at `/work`; its own configuration and data in the guest's `/root` and `/tmp`, which are not in the changeset | [0005](0005-the-command-sandbox.md) |
| To be reviewed | One changeset and one signed receipt for the whole sandbox session; a request to any host the policy does not allow is refused and recorded | [0019](0019-signed-receipts.md), [0024](0024-the-sandbox-session.md), [0028](0028-a-denial-names-the-policy-line.md) |

- **The test of what ampoule provides uses a generic program,** a shell script from a read-only grant: it runs in the guest, writes to `/work` and to `/tmp`, only `/work` is in the changeset, and the granted folder cannot be written. The granted port has its own real-VM test ([ADR 0034](0034-a-host-port-as-a-grant.md)).

### Criteria

| Criterion | How it is checked |
|---|---|
| A program from a read-only grant runs in the guest, with no pack | The real-VM test `a_program_from_a_read_only_grant_runs_in_the_guest_and_writes_only_to_the_workspace` |
| What it wrote to the workspace is in the changeset; what it wrote elsewhere in the guest is not | The same test |
| The granted folder is not writable | The same test |
| A granted host port is reached from the guest | The real-VM test of [ADR 0034](0034-a-host-port-as-a-grant.md) |
| ampoule names no harness | A search of the repository for the harnesses' names finds only this ADR's evidence |

Checked on 2026-12-06: the generic test passes in 1.4 seconds.

### Evidence that a whole harness works in the guest

Crush 0.105.0 was tried as the harness on 2026-12-06 to find out whether this works, not to choose it. It ran from a read-only grant of a folder that held only its binary (about 100 MB), with its approvals off, in `/work`, and its configuration and data outside `/work`. Each result is one run, by hand, not recorded in ledgerbook:

| Model server | Model | Result | Time |
|---|---|---|---|
| A fake server on the host, answering one shell call | none | The loop completed: the call ran in the guest and its file was in the changeset | 6.8 s |
| `llama-server`, llama.cpp build 12681, port 9931 | Qwen3.6-35B-A3B (GGUF) | Fixed a script that subtracted instead of adding, and checked it; one changed file | 16.7 s |
| `mlx_lm.server` 0.32.2, port 8080 | Qwen3.6-35B-A3B, 3-bit | The same; one changed file | 42 s |
| `mlx_lm.server`, port 8080 | Qwen3-4B, 4-bit | Never finished in five runs: once an invalid tool call, otherwise no call | |

What this shows about the sandbox:

- **A model on either runtime is reached through a granted port,** including 8080, where `mlx_lm.server` listens by default ([ADR 0037](0037-the-proxy-port-as-a-setting.md)).
- **A harness's own network requests are refused and recorded.** Crush checked GitHub for a newer release on every run; the relay refused it, and the run named `hosts = ["api.github.com"]` as the line that would allow it, which a user of that harness should not add.
- **Only the project's change is reviewed.** The harness's configuration and data were in the guest, outside the changeset.

What it does not show, and ampoule does not decide:

- Which harness is best. The same check found that Codex CLI speaks only the Responses API, which `mlx_lm.server` does not serve; that Crush is FSL-1.1-MIT, source-available and not open source; and that opencode is MIT and about 130 MB. These are findings for the harness product's field check.
- How a model server is run. On a 24 GB machine `mlx_lm.server` ran out of GPU memory with the 16 GB model until started with `--prompt-cache-size 1 --kv-bits 4 --quantized-kv-start 0 --prefill-step-size 256`; that is a setting of the model server.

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

## Open questions

- None for this piece.

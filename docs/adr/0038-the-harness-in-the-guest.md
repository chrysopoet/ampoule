---
number: 0038
title: "The harness in the guest: Crush as a pack, with its approvals off, on a local model through a granted port"
type: piece
status: Approved
date: 2026-12-06
amends: []
needs: [0022, 0030, 0031, 0034, 0037]
---
# ADR 0038: The harness in the guest: Crush as a pack, with its approvals off, on a local model through a granted port

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options, which the owner applied to this step on 2026-12-06.

## Context

The owner chose to run the whole agent in the guest, and a local model first (plan step 11, choices 3.1.9, 3.1.10 and 3.1.16). The guest is the boundary, so the harness asks nothing: what leaves the world is decided by the policy before and the changeset after. A host port is a grant ([ADR 0034](0034-a-host-port-as-a-grant.md)), and the guest's proxy port no longer takes 8080 ([ADR 0037](0037-the-proxy-port-as-a-setting.md)). What was left: which harness, as which pack, told how to run without asking, and a test of the loop with no model.

A harness must work with both supported runtimes, llama.cpp and MLX (chrysopoet principles 0006), through their servers, `llama-server` and `mlx_lm.server`.

### The field check

Read on 2026-12-06 from each project's releases and source, not its marketing. The plan had recommended Codex CLI from memory; the check overturned that.

| Harness | Linux arm64 | Size | Checksums | API for a custom server | Runs one prompt with no approvals |
|---|---|---|---|---|---|
| **Crush** 0.105.0 (Charm) | static Go binary | 29 MB archive | `checksums.txt`, signed | Chat Completions | `crush run -yy` |
| Codex CLI 0.174.0 (OpenAI) | static musl binary | 86–118 MB | sigstore | **Responses only**: `wire_api = "chat"` is refused | `codex exec --dangerously-bypass-approvals-and-sandbox` |
| opencode 2.4.5 | Bun-compiled binary | 130 MB | `SHA256SUMS` | Chat Completions | `opencode run`, permissions in its config |
| Goose 1.62.0 (Block) | musl binary in 1.61.1; **1.62.0 has no Linux CLI asset** | 50 MB | none of its own | Chat Completions | `goose run`, `GOOSE_MODE=auto` |
| Qwen Code 0.29.4 | Node 22 | 95 MB | `SHA256SUMS` | Chat Completions | yes |
| Aider, OpenHands, mini-swe-agent | need Python | | | Chat Completions | partly; Aider edits by text, not a tool loop |

- **`mlx_lm.server` has no `/v1/responses`** (`mlx_lm/server.py` routes only `/v1/completions` and `/v1/chat/completions`), and `llama-server` has had it since January 2026. Codex speaks only Responses, so it would work with llama.cpp and not with MLX, and fails the rule of every runtime.
- **Crush** is the smallest static binary, with signed checksums; it speaks Chat Completions with native tool calls, which both servers answer; `crush run -yy` runs one prompt and exits with every prompt and block list off; it has no OS sandbox of its own to turn off.

## Decision

- **The first harness is Crush, as a pack:** `crush@0.105.0` in the catalog, Charm's official archive checked against its `checksums.txt`, layout `top`, with a `crush` script at `bin/crush` that starts the binary at the pack's top ([ADR 0031](0031-the-c-compiler-pack.md)'s mechanism). The policy names it like any toolchain pack (`toolchains = ["crush@0.105.0"]`). ampoule does not redistribute it: the user's machine downloads it from Charm's release, as for every pack.
- **Run with its approvals off:** `crush run -q -yy -D /tmp/crush 'PROMPT'` in `/work`. `-yy` turns off the questions and the list of commands it blocks; inside the guest nothing is left on the host for a tool to reach, so no tool of the harness needs routing or asking (plan 3.1.16). `-D /tmp/crush` keeps its data, and `/root/.config/crush/crush.json` its configuration, outside the workspace, so the changeset holds only what the agent changed in the project.
- **The model on a granted port:** an `openai-compat` provider whose `base_url` is the granted port at the guest's `127.0.0.1` (`/v1`). `CRUSH_DISABLE_METRICS=1` and `CRUSH_DISABLE_PROVIDER_AUTO_UPDATE=1` turn off its metrics and its fetch of a model list.
- **No new command.** The recipe is the policy, the configuration file and the command line, in the CLI's README, with the test as the full example. A command that writes the configuration waits for a second harness or a user who needs it, so it is not designed from one case.
- **The test of the loop, without a model:** a real-VM test starts a fake model server on the host that speaks streamed Chat Completions and decides by what it is asked, never by timing: asked with tools and no tool result, it asks for one shell call (`echo hi > out.txt`); asked with the call's result, it answers with text; asked with no tools (Crush's title for a session), it answers with text. The test checks that Crush exits 0, that the model was given the call's result, that `out.txt` is in the changeset, and that the receipt names the port. It needs the network when this user's store has no pack, so it is in the 1-hour group, like the other pack tests.

### Criteria

| Criterion | How it is checked |
|---|---|
| The pack is fetched, checked and on `PATH` in the guest | The catalog line, made by `ampoule-toolchain-catalog crush 0.105.0`; the real-VM test |
| The harness runs a tool call the model asks for, in the guest, with no question, and finishes on the model's answer | The real-VM test with the fake model server |
| What the agent wrote is in the changeset, and its configuration and data are not | The same test: the changeset has `out.txt` |

Checked on 2026-12-06: the real-VM test passes in 6.8 seconds with the pack in the store; the pack's tree is `93b65352…`. Earlier the same day, a hand run of the same loop showed Crush's three requests (a title with no tools, the request with 27 tools, and the one with the call's result).

**Not verified:** a real model on either server (whether a given model's tool calls are parsed well by `mlx_lm.server` depends on the model); Linux and Windows hosts; x86-64, which has no pack line.

## Consequences

**Positive**
- An agent runs a whole task in the guest on a local model, with no secret, no question, and one changeset and receipt for the session.
- The same harness works with llama.cpp and MLX.

**Negative**
- **Crush's licence is FSL-1.1-MIT,** source-available and not OSI open source until each release becomes MIT two years after it. It allows use, and forbids offering a product that competes with Crush. ampoule neither ships nor redistributes it, but the owner should know. If that is not acceptable, opencode (MIT, Chat Completions, 130 MB) is the next choice.
- **Crush checks GitHub for a newer release every time,** and cannot be told not to (`internal/update`). In the guest the relay refuses it, the receipt records the refusal, and a run reports `hosts = ["api.github.com"]` as the line that would allow it. The user should not add it.
- The catalog has one more line to keep current, by a reviewed change per version.

## Alternatives considered

- **Codex CLI,** the plan's recommendation. Rejected: it speaks only the Responses API, which `mlx_lm.server` does not serve.
- **Codex CLI with a translating proxy for MLX.** Rejected: a second program to build, ship and keep in step with two APIs, for one harness.
- **opencode.** Kept as the next choice: an MIT licence, but a 130 MB binary and permissions set through its configuration rather than a flag.
- **Goose.** Rejected for now: its latest release has no Linux CLI asset, and it publishes no checksums of its own.
- **Python harnesses (Aider, OpenHands, mini-swe-agent).** Rejected: each needs a Python pack, and Aider is not a tool loop.
- **Removing the proxy from Crush's environment** to silence its update check. Rejected: the commands it runs inherit that environment and would lose the relay.
- **A command that writes the harness's configuration** (`ampoule vm agent`). Deferred: one harness is too few to design it from.

## Open questions

- None for this piece. A remote model, with its key as a relay placeholder, is a later step.

---
number: 0026
title: "One list of what comes next: ADRs 0021, 0023 and 0024 merged, without duplicates or contradictions, in one order"
type: deferred
status: Approved
date: 2026-12-05
amends: [0021, 0022, 0023]
needs: [0022, 0024, 0025]
---
# ADR 0026: One list of what comes next: ADRs 0021, 0023 and 0024 merged, without duplicates or contradictions, in one order

Approved by the owner on 2026-12-05.

## Context

[ADR 0021](0021-what-ampoule-needs-next.md), [ADR 0023](0023-less-friction-for-an-agent-loop.md) and [ADR 0024](0024-toolchain-packs.md) each list work that is not built. Read together on 2026-12-05, against the code:

- **Built since:** [ADR 0022](0022-the-vm-and-the-native-sandbox.md) (the `vm` and `native` names) and [ADR 0025](0025-a-workspace-made-on-first-use.md), which replaced 0023 I3.
- **Not built:** 0021 A (sandbox session) and B (default policy), 0024 (no `ampoule-toolchain` crate), and 0021 C (the organisation's plan still says the sandbox is not started).
- **Duplicates:**

| Item | Appears in |
|---|---|
| Live output | 0021 E; 0023 T1 |
| A download on first use, on the host, checked against a digest | 0023 I1 (image); 0024 (packs) |
| `policy suggest` | 0023 N2, N7; 0024 "Which version" |
| A denial that names the policy line to add | 0023 N3 (no terminal); 0023 O2 |
| Distribution | 0021 D; 0023 I1's open question, I2 |
| A host folder mounted read-only in the guest | 0023 N1, R2; 0024 |

- **Contradictions:**

| # | Contradiction |
|---|---|
| 1 | 0021 E asks for more image variants; 0024 makes no more language variants |
| 2 | 0023 W2 needs an image variant with the agent's runtime; 0024 has no variants |
| 3 | 0023 N2 proposes "the matching image"; after 0024 there is one image |
| 4 | 0023 orders O1 (step 4) before R3 (step 5), but O1 pushes the changeset applied as a branch, which is R3 |
| 5 | 0023 N3 asks "in a sandbox session on a terminal"; a sandbox session reads JSON lines on standard input (0021 A), so it never has one |
| 6 | 0021 A and 0022 name the command `ampoule vm sandbox session`, which is not a verb or a noun-verb pair (the coding style principles) |
| 7 | 0021 B's golden path (`vm run -- make test`) runs with the default policy, which has no toolchain once 0024 removes the `rust` variant |
| 8 | 0021 D names x86-64 images only; 0024's catalog also has an architecture |
| 9 | 0021 E puts live output "when a caller needs it"; 0023 puts T1 in its first step |
| 10 | 0021's open question "which of A to E" is answered in its own Decision |

## Decision

This ADR replaces the order of 0021 and of 0023 ("Order"). Their items, reasons and criteria stand, except where this ADR says otherwise. Each item still gets its own ADR, with a field check, before it is built.

### Resolutions

| # | Resolution |
|---|---|
| 1 | 0024 wins: 0021 E's "more image variants" is dropped |
| 2 | W2's agent runtime is a toolchain pack |
| 3 | `policy suggest` writes the `toolchains` list ([ADR 0024](0024-toolchain-packs.md)), the registry hosts and the git host |
| 4 | R3 comes before O1 |
| 5 | N3's question is an event of the sandbox session's protocol (below) |
| 6 | The command is `ampoule vm session` (below) |
| 7 | The default policy holds no toolchain (below) |
| 8 | x86-64 images and x86-64 packs |
| 9 | Live output is built with the sandbox session; the PTY of T1 with W2 |
| 10 | Closed by this list |
| — | One download-and-check mechanism serves the image (I1) and packs (0024) |
| — | One rule for a denied host or folder: the error carries the policy line to add (N3 without a terminal, O2) |
| — | R2's per-workspace folder comes from workroom (the product principles, local data) |

### The owner's choices

Made by the owner on 2026-12-05, from the options with their trade-offs:

| Item | Choice |
|---|---|
| Sandbox session's command | `ampoule vm session`. The glossary term stays *sandbox session*. This replaces the name in 0021 A and 0022 |
| Default policy | The `base` image and no toolchain. The golden path uses a command the base image holds; a toolchain comes only from a policy the user wrote |
| Ignored paths that are reviewed anyway (R1) | A `review = [paths]` list in the policy |
| The libc | Measured first. If official Rust or Node builds fail on musl, the base moves to a glibc distribution; which one (such as Debian slim or Wolfi) is decided in that item's ADR |
| A denied host asked about once (N3) | The sandbox session writes a question as a JSON-lines event, and its driver answers it. With no answer the request is refused as in item 6 |
| First catalog of packs | Rust, Node, Go, and a C compiler pack for crates with C code and cgo |
| Where the image is fetched from (I1) | This repository's release assets, trusted by the digest in `image/lock` |
| libkrun and libkrunfw (I2) | A formula in `chrysopoet/homebrew-tap` that depends on their formulae. libkrunfw is not redistributed by ampoule, and no Developer ID is needed |
| Where the agent runs | W2: the whole agent in the guest |
| W2's first model | A local model, through a host port grant (N5), which moves into phase 3 |
| The outbox's first actions (O1) | `git push` and opening a pull request. An unrecognised `POST` to an allowed host follows the relay's rules |
| Checkpoints (O3) | Bounded by count and disk. The agent or the user may go back; the receipt records each return |
| Package cache (N1) | cargo and npm first, with a size cap and least-recently-used eviction, in `~/.chrysopoet/ampoule/` |
| Secrets and the receipt key | The system's keychain behind one port: Keychain on macOS, Secret Service on Linux, Credential Manager on Windows |
| Machines | A Linux machine with KVM and a Windows x86-64 machine are available. No Developer ID and no x86-64 machine |

### Order

**Phase 0**
1. The organisation's plan brought up to date (0021 C), with its standalone example (`ampoule run --read …`), which contradicts 0021 B and [ADR 0022](0022-the-vm-and-the-native-sandbox.md). An organisation change.
2. The VM sandbox's tests run on the Linux machine with KVM, so Linux behaviour is verified and every later item is verified there too. How the tests reach the machine is that item's ADR.

**Phase 1: the sandbox session**

3. The sandbox session (0021 A) as `ampoule vm session`, with live output (0023 T1) and ignored paths out of the review, with `review` (0023 R1).
4. The default policy (0021 B).
5. A command never waits for input (0023 T2). Moved up: without it a command in a sandbox session waits until its time limit.
6. A denial names the policy line to add (0023 N3 without a terminal, O2).

**Phase 2: toolchains and install**

7. The libc measured (0024's open question), before an image is published.
8. Toolchain packs ([ADR 0024](0024-toolchain-packs.md)), with the first catalog above and ADR 0014's criteria measured again on the Rust pack.
9. The image fetched on first use (0023 I1), from release assets, through the mechanism of 8.
10. The tap formula (0023 I2).

**Phase 3: the agent in the guest**

11. W2, with "the harness stops asking" (0023), the PTY of T1, and the agent's runtime as a pack.
12. A host port as a grant (0023 N5), for the local model.

**Phase 4: review and actions that leave the world**

13. A changeset as a patch or a branch, with a three-way merge (0023 R3).
14. The outbox (0023 O1).
15. Checkpoints (0023 O3).

**Phase 5: network and caches**

16. `policy suggest` (0023 N2, N7; 0024).
17. The package cache (0023 N1).
18. The build cache (0023 R2).
19. A denied host asked about once, as a JSON-lines event (0023 N3).
20. A guest port on the host (0023 N6).
21. Requests by method (0023 N4), off by default.

**Phase 6: Windows and the keychain**

22. The native sandbox on Windows: its ADR (AppContainer with a job object is the candidate, [ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)), built and tested on the Windows machine. It depends on no item above, so it may run beside phases 3 to 5.
23. Secrets and the receipt key in the system's keychain, one adapter for each system.

**When a caller needs them:** removing a large copy in the background, chunked request bodies over inspected HTTPS (0021 E).

**Waiting for a machine or a release** (0021 D, updated):

| Work | Waits for |
|---|---|
| Commands on Windows | A libkrun release with its Windows backend |
| x86-64 images and packs | An x86-64 machine |
| GPU grants of the native sandbox on Linux | A Linux host with a GPU |
| A download of ampoule outside the tap | A Developer ID and notarisation; not needed while the tap is the way to install |

## Consequences

**Positive**
- One list and one order, with no item stated twice and none that contradicts an approved decision.
- Cheap items that prevent hangs and wasted work (T2, the libc measurement) come before what depends on them.
- Linux behaviour is verified from phase 0, not only built and linted.
- The agent runs whole in the guest with a local model: no secret and no remote service is needed for the main path.

**Negative**
- The order of 0023 is changed in four places (T2, R3, the PTY, N5), each with its reason above.
- Phase 2 waits on a measurement whose result may change the base image and its build script (ADR 0006).
- While this repository is private, fetching the image from its release assets needs GitHub authentication.
- Ampoule is installed through Homebrew; another way to install waits for a Developer ID.
- The agent may go back to a checkpoint without the user, so the receipt, not the user, is what records it.

## Alternatives considered

- **Editing ADRs 0021 and 0023.** Rejected: an approved ADR is not edited to change its decision (organisation ADR 0000).
- **Keeping the three lists and an informal order.** Rejected: the contradictions would stay in approved documents.
- **W1, the agent on the host with its commands in the guest.** Rejected by the owner: safety would depend on every tool of the harness being routed into the sandbox session. Reopened only for a harness that cannot run in a guest.
- **The other options of each choice above** (keeping `vm sandbox session`, a default policy from `policy suggest`, no `review` override, Alpine with musl builds or a compatibility layer, asking on `/dev/tty`, a smaller or larger first catalog, a separate public store or an explicit fetch step, shipping libkrun beside the binary, a remote model first, queueing every `POST`, only the user going back, pip from the start, a file for secrets). Weighed on 2026-12-05 and not chosen.

## Open questions

Decided in each item's ADR:

- **Which glibc distribution,** if the libc measurement needs one (item 7).
- **How the tests reach the Linux machine** (item 2), and whether its group fits the local time limits.
- **Which harness W2 serves first,** and how it is told to run without approvals (item 11).
- **The bounds** of checkpoints (item 15) and of the package cache (item 17).

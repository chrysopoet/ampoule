---
number: 0038
title: "What remains of the list: the steps that need the owner, and the order of the rest"
type: deferred
status: Proposed
date: 2026-12-05
amends: []
needs: [0027, 0029, 0032, 0033, 0035, 0036, 0037]
---
# ADR 0038: What remains of the list: the steps that need the owner, and the order of the rest

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) ordered the work in 23 items. On 2026-12-05 a loop that approved its own ADRs, under the owner's standing instruction, built these:

| Item | ADR | What was built |
|---|---|---|
| 1 | (organisation) | The plan's facts about ampoule brought up to date |
| 3 | [0027](0027-the-sandbox-session.md), [0028](0028-ignored-paths-out-of-the-review.md) | The sandbox session with live output; ignored paths out of the review, with `review` |
| 4 | [0029](0029-the-default-policy.md) | The default policy |
| 5 | [0030](0030-a-command-never-waits-for-input.md) | A command never waits for input |
| 6 | [0031](0031-a-denial-names-the-policy-line.md) | A denied host names the policy line to add (not a denied folder) |
| 7 | [0032](0032-a-glibc-base-image.md) | The libc measured; a glibc base from Wolfi; the agent as the first process |
| 8 | [0033](0033-toolchain-packs-as-built.md), [0034](0034-the-c-compiler-pack.md) | Toolchain packs (Node, Go, Rust) and the C compiler pack (Zig); ADR 0014's criteria met again |
| 9 | [0035](0035-the-image-fetched-on-first-use.md) | The image fetched on first use, through the packs' mechanism (the release is not published) |
| 11 (part) | [0036](0036-a-terminal-in-the-guest.md) | A terminal in the guest, `ampoule vm shell` |
| 12 | [0037](0037-a-host-port-as-a-grant.md) | A host port as a grant |

The loop stopped before the rest, for the length of the session, not for a reason in the work. The organisation's plan and positioning note were read again (2026-12-05): the plan's facts about ampoule are current; the positioning note's row on ampoule still speaks of the relay as planned, which is the owner's analysis to update.

## Decision (proposed)

### What needs the owner first

| Step | Why | What it unblocks |
|---|---|---|
| Publish the release `image-b14e0c6c54a8` with the archive `image/build` writes (`rootfs-aarch64.tar.gz`, SHA-256 `15e997e7…`), and decide whether the repository is public, or how the release is reached while it is private | Publishing is outward-facing; a private repository's assets need sign-in | The real fetch of ADR 0035, and the one-line golden path in the main README (ADR 0029) |
| Give the way to reach the Linux machine with KVM (item 2) and the Windows machine (item 22) | A loop on this Mac cannot reach them | Linux behaviour verified; the native sandbox on Windows |
| Allow the change in `chrysopoet/homebrew-tap` (item 10) | Another repository | Install with Homebrew, libkrun and libkrunfw with it |
| An x86-64 machine (unchanged from ADR 0026) | Packages, digests and packs for x86-64 | x86-64 images and packs |

### The order of the rest (recommended)

1. **Item 11, the rest of W2:** the harness as a pack, run with its approvals off, reaching a local model on a granted host port. The recommendation is OpenAI's Codex CLI, whose official musl build is one file and which runs without approvals by its own flag; a field check first, against the other harnesses that run in a Linux guest and speak to a local OpenAI-compatible server. A test with a fake model server on the host that answers with one tool call, so the loop is checked end to end without a model. A model server must not listen on 8080, the guest's proxy port (ADR 0037).
2. **Items 13 to 15:** a changeset as a patch or a branch with a three-way merge; the outbox (`git push` and a pull request); checkpoints.
3. **Items 16 to 21:** `policy suggest`; the package cache; the build cache; a denied host asked about once, as a JSON-lines event; a guest port on the host; requests by method.
4. **Item 23:** secrets and the receipt key in the system's keychain (macOS first, which this machine can test).
5. **Items 2 and 22** as soon as the machines are reachable; item 22 can run beside the others.

Each is still its own ADR, with a field check where ADR 0026 asks for one.

### Not verified, and still so after the loop

- The VM sandbox on Linux and on Windows (crosscheck builds and lints Windows, and runs the Linux tests in a container without KVM).
- The fetch of the image from the release (not published).
- x86-64 (nothing pinned for it).
- The local test groups' time limits were not measured in this loop: the workspace's tests take about a minute, the real-VM tests about two (more when the packs are fetched from the network, which belongs to the 1-hour group).

## Consequences

**Positive**
- The owner sees in one place what is built, what waits for them, and the order proposed for the rest.

**Negative**
- Until the release is published, a machine without the image needs Docker and `image/build`.

## Alternatives considered

- **Going on without stopping.** Not taken: the loop's own rule is to stop and ask once what it can build is done or, as here, when it cannot go on well in one session; every remaining item is still in order above.

## Open questions

- **For the owner:** the release (publish now, and how while the repository is private), the access to the Linux and Windows machines, and the change in the tap repository.
- **For item 11:** whether the first harness is Codex CLI, as recommended, after the field check.

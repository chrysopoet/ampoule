---
number: 0023
title: "Less friction for an agent loop: install, review, network and where the agent runs"
type: deferred
status: Approved
date: 2026-12-05
amends: []
needs: [0004, 0005, 0009, 0010, 0011, 0014, 0019, 0020]
---
# ADR 0023: Less friction for an agent loop: install, review, network and where the agent runs

## Context

[ADR 0021](0021-what-ampoule-needs-next.md) lists what comes next: a sandbox session (A), a default policy (B), and smaller pieces (E). This ADR is about the friction that remains when a developer uses the sandbox for an agent that writes code, once A and B exist. It follows one developer from install to the review of a day's work, and lists only what 0021 does not already say. It is a list of proposals, not a design: each item gets its own ADR before it is built.

What stops a developer today, read from the code and the READMEs on 2026-12-05:

- **Install.** The image exists only after `image/build`, which needs Docker and the network ([image README](../../image/README.md)). The runner finds libkrunfw only because it sets `DYLD_FALLBACK_LIBRARY_PATH` to `/opt/homebrew/lib` (`ampoule-krun/src/machine.rs`).
- **First run.** A run needs a workspace (`workroom init`), and `no_workspace` is the error otherwise.
- **The loop.** The agent protocol has no terminal. The changeset lists every file the copy changed, including build output. Dependencies are fetched again in every run, and the policy needs the registry host names written by hand. A denied host is a `403` that the user finds in the receipt afterwards. Apply is all or nothing and refuses a file that also changed on the host.
- **Approvals.** A harness that acts on the real machine asks its user before each write, command or request, or grants ahead of time and stops at the first action outside the grant. In daily use that question is the largest friction. Inside ampoule's world an action is reversible, so only what leaves the world needs the user.
- **Who calls the sandbox.** Common agent harnesses start a new process for each shell command. A sandbox session driven by one process through JSON lines ([ADR 0021](0021-what-ampoule-needs-next.md), A) does not fit them as it is.

## Decision

Nothing is built by this ADR. When approved, it fixes the direction and the order below. Each item is its own ADR, with a field check first, measured with ledgerbook.

### Install

- **I1. The image is fetched on first use.** `vm run` downloads the image that this build's `image/lock` pins, from a release asset, and checks it against the digest that a run already checks ([ADR 0011](0011-the-image-of-a-run.md)). The digest is the trust, so a download adds no new trust. `image/build` stays for whoever wants to build it. The download is an exception to "no network in tests": it has a test double that can fail on demand (principles, testing).
- **I2. libkrun and libkrunfw are installed with ampoule.** A tap formula declares them, or both ship beside the binary. Shipping depends on the libkrunfw licence question left open by [ADR 0004](0004-the-sandbox-mechanism.md). The runner then needs no library path.
- **I3. A workspace is offered, not required first.** On a terminal, `vm run` in a folder with no workspace asks to create one, and a flag answers the question for a script; workroom owns the rule and ampoule only asks it ([ADR 0009](0009-the-sandbox-command.md)).

### Review

- **R1. Ignored paths stay out of the review.** What the project's ignore rules cover (`target/`, `node_modules/`) stays in the copy for the sandbox session but is not in the changeset shown or applied, unless the policy says otherwise. The changeset keeps its exactness ([ADR 0005](0005-the-command-sandbox.md)) for what it does list.
- **R2. A build cache survives between sessions.** A per-workspace folder for build output is mounted in the copy, so a second sandbox session builds incrementally. It is outside the changeset by R1.
- **R3. A changeset leaves as a patch or a branch,** so the user reviews it in their own tools, and it applies file by file. When a file also changed on the host, a three-way merge is offered, and a conflict is a typed refusal that names the file. This extends the apply of [ADR 0009](0009-the-sandbox-command.md).

### Network

- **N1. A per-user package cache** for the common registries (cargo, npm, pip), filled through the relay and mounted read-only in the guest, so dependencies are fetched once, and a later sandbox session needs no registry host in its policy. A cache holds only what the relay allowed ([ADR 0010](0010-https-through-the-relay.md), [ADR 0020](0020-https-inspection.md)), and the receipt names a cache hit.
- **N2. A policy is proposed from the project, never granted from it.** `ampoule policy suggest` reads the project (`Cargo.toml`, `package.json`) and prints a policy file: the matching image and the registry hosts. The user reads and saves it. Deny by default holds: nothing is granted that the user did not write down.
- **N3. A denied host is asked about once.** In a sandbox session on a terminal, the first request to a host the policy does not allow pauses, and the user chooses allow for this sandbox session, allow and write into the policy file, or refuse. The choice is in the receipt ([ADR 0019](0019-signed-receipts.md)). With no terminal, the denial is a typed error that carries the exact policy line to add, and nothing waits.

- **N4. Requests decided by method, as an option.** A policy may allow `GET` and `HEAD` to any host while every other method goes only to its allowed hosts, so reading documentation needs no grant. Off by default: a `GET` can still carry the workspace's content out in its URL, though no secret, since secrets are not in the guest. Turning it on is a line the user writes.
- **N5. A port on the host, as a grant.** A policy may name a host port (`ports = ["127.0.0.1:5432"]`), such as a development database or a local model server, which the guest reaches over its connection to the host. Nothing on the host's loopback is reachable without it. The guest's own loopback needs nothing: a server the agent starts in the guest is reached by its tests there.
- **N6. A guest port shown on the host.** A sandbox session may forward a port of the guest to the host's loopback, so the user opens the agent's development server in a browser. Bound to `127.0.0.1` only.
- **N7. Credentials for git go over HTTPS.** A token is a placeholder secret bound to the git host ([ADR 0010](0010-https-through-the-relay.md)). SSH remotes do not pass through an HTTP relay, so `policy suggest` proposes the HTTPS form of a project's remote.

### Terminal

- **T1. A terminal in the guest and live output.** A PTY over the guest's connection, so an interactive tool and a long command show output as it comes. This is [ADR 0021](0021-what-ampoule-needs-next.md) E's live output, with a terminal added.

- **T2. A command never waits for input.** The guest sets non-interactive defaults (`CI=1`, `GIT_PAGER=cat`, `PAGER=cat`, `EDITOR=true`, `GIT_TERMINAL_PROMPT=0`) and closes standard input unless the sandbox session gives a terminal. A command that still reads input is reported with its own outcome, not left to its time limit.

### Leaving and entering the world

- **O1. An outbox for actions that leave the world.** `git push`, opening a pull request, publishing a package and deploying are refused in the guest with a typed error the agent reads ("queued for the user"), and listed in the sandbox session's outcome. At the end the user sees the changeset and the queued actions together, and approves them in one step; the host carries them out with the user's own credentials, and a push becomes the changeset applied as a branch (R3) and pushed. The receipt names each.
- **O2. A denied read names its grant.** A read of a host folder the policy does not grant fails in the guest; the sandbox session's outcome carries the grant line to add, so the next sandbox session has it. Adding a folder to a running guest is not assumed possible (see Open questions).
- **O3. Checkpoints in a sandbox session.** After each command the sandbox session keeps a clone of the copy, so the user or the agent can go back to the state after any step without starting again. Undo after replaces approve before. Clones are cheap on APFS ([ADR 0016](0016-a-workspace-read-by-several-threads.md)); how many are kept is bounded.

### Where the agent runs

Two designs fit a harness that starts a process for each command. Choosing one is the owner's decision, and its ADR comes before any code for it.

- **W1. The agent runs on the host and each of its commands runs in the sandbox session's guest.** It needs something that outlives one process: a sandbox session server on a socket, an MCP server, or a shell shim the harness uses in place of its shell. [ADR 0021](0021-what-ampoule-needs-next.md) rejected a daemon "for now"; this reopens that for the harness case only.
- **W2. The whole agent runs in the guest.** It needs T1, an image with the agent's runtime (a variant like those of [ADR 0014](0014-image-variants-and-a-rust-toolchain.md)), and a way to reach a model. A remote model's key is a secret the relay replaces with a placeholder, so the key never enters the guest. A local model needs a grant to the host's loopback, which is not built.

The recommendation is W2 for its advantage over a sandbox that only confines commands: no secret in the guest, and one receipt for the agent's whole sandbox session. W1 comes first if a harness that cannot be put in a guest has to be served.

### The harness stops asking

Decided by the owner on 2026-12-05: a harness used with ampoule does not ask its user to approve an action that ampoule contains. The sandbox is the boundary, so a question per file write, command or request adds friction and no safety. What is left for the user is what leaves the world, and that is decided once: the policy before, the changeset after.

- **Only for what goes through ampoule.** A harness's own file tools write to the host directly, not through its shell. Under W1 they would act on the real project with no question and no sandbox, so W1 turns the harness's approvals off only when every one of its tools (files, shell, network) goes to the sandbox session; a tool that cannot is left asking, or removed. Under W2 every tool runs in the guest, so the harness runs with its approvals off, and nothing is left on the host to bypass.
- **This makes a stronger case for W2.** Under W1, running without questions is safe only if every tool of the harness is routed into the sandbox session, which depends on what each harness lets a caller replace, and a tool missed or added in a later release of the harness writes to the real project unasked. Under W2 the safety does not depend on the harness at all: the boundary is the guest, whatever tools the harness has or gains. W1 also keeps the question per action for any tool it cannot route, which is the friction this ADR is about.
- **How each harness is told** (its own setting or flag for running without approvals) is part of the W1 or W2 ADR, with a test that a tool not routed to ampoule is refused or still asks.

### Order

1. [ADR 0021](0021-what-ampoule-needs-next.md) A and B, with T1 and R1 (without R1 a sandbox session's one diff holds thousands of build files).
2. I1, I2 and I3, which make the golden path one line with nothing installed but ampoule.
3. W1 or W2, decided by the owner.
4. T2, O1 and O3, which remove the questions a harness asks today.
5. N1, N2, N3, N5, N6, N7, O2 and R2, R3; N4 last, as an option.

### Criteria, set before the work

Measured with ledgerbook on one task (a real change to a Rust project and to a Node project), against running the same commands on the host:

| Measure | Target |
|---|---|
| Steps from a machine with only ampoule installed to the first result | 2: install, run |
| Seconds from install to the first result, with the image download | recorded, with its spread |
| Files in the review after a build | the files the task changed, not the build output |
| Second sandbox session's build time against the first, same project | within 20% of the host's incremental build |
| Network requests to registries in a second sandbox session | 0 for cached packages |
| A secret's value in the guest's memory or disk, W2 | 0 hits, as in [ADR 0013](0013-the-command-sandbox-against-its-criteria.md) |

## Consequences

**Positive**
- A developer reaches a first result with one install and one command, and reviews the changes they care about in tools they already use.
- The network grants are written once or answered once, not rediscovered from a `403`.
- W2 makes the secret handling, which sets ampoule apart, the way an agent is used.

**Negative**
- I1 makes the first run need the network, and the release asset a place to keep and sign.
- R1 hides files the user did not ask to see: a changed ignored file is not reviewed, so the policy must be able to name paths that are reviewed anyway.
- N1 is a cache that holds downloaded code between sessions, a new thing to bound, clear and verify.
- N3 asks a question during a run, which a script must never wait on.
- N4, when turned on, opens a channel out of the world through URLs; that is why it is off by default.
- N5 lets the guest reach a service on the host, which the service must be able to bear: a grant to a database is a grant to its data.
- O1 needs each outward action recognised in the guest (git, package publishers); one it does not recognise goes through the relay's rules as any request does.
- O3 keeps clones of the copy during a sandbox session, which costs disk for a large workspace.

## Alternatives considered

- **Flags for grants and hosts instead of N2 and N3.** Rejected, as in [ADR 0021](0021-what-ampoule-needs-next.md): a second way to write a policy.
- **Allow the registries of the detected project without a proposal.** Rejected: it grants a network that no one wrote down.
- **Docker as the way to get the image.** Rejected: it keeps the first run's dependency that I1 removes.
- **A warm pool of booted guests** to hide the boot. Rejected by [ADR 0004](0004-the-sandbox-mechanism.md), and a boot is 153 ms.

## Open questions

- **Which of W1 and W2** (the owner's).
- **The field check is not done.** The alternatives were named from memory, not checked against their current releases: Docker's sandboxes for agents and Dagger's container-use are the nearest, and each harness's own sandbox is the one users already have. Each item's ADR does the check and says what could not be verified.
- **Where release assets live and who signs them** (I1), and whether the first run's download is acceptable to the owner or needs an install step instead.
- **How a policy names reviewed ignored paths** (R1).
- **Which registries N1 covers first**, and the bound of the cache.
- **Whether libkrun can add a shared folder to a running guest** (O2). Not checked.
- **Which outward actions O1 recognises first,** and whether an unrecognised `POST` to an allowed host should be queued too.
- **How many checkpoints O3 keeps,** and whether the agent may go back on its own or only the user.
- **Tests that need Docker or a browser** in the guest: a headless browser could be a toolchain pack ([ADR 0024](0024-toolchain-packs.md)); Docker in the guest is a decision of its own.

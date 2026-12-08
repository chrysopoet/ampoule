# Plan: what comes next for ampoule

Written on 2026-12-05, and brought up to date on 2026-12-06 for ADRs 0039 to 0045 (section 1.1, step 8, section 1.4), and on 2026-12-08 for step 13 ([ADR 0063](adr/0063-changesets-per-file-and-as-patches-or-branches.md)), from four lists of unbuilt work that were kept as ADRs, which are removed: what ampoule needs next, less friction for an agent loop, one list of what comes next, and what remains of the list. Their history is in version control. This plan holds all of their content once, with one order. Topics are the numbered sections 1 to 9. The work is **steps 1 to 33**, in the order to build them. A step marked `[x]` is built; `[ ]` is open. A step that is built names the ADR that decided it, and an ADR still comes before each step that is not built, with a field check first, measured with ledgerbook.

## 1. Where it stands

### 1.1 Built

The supervisor, which has since moved to sequester, another product ([ADR 0062](adr/0062-the-supervisor-moves-to-sequester.md)); the command sandbox (a libkrun microVM over a copy-on-write workspace, a relay for the network with placeholders for secrets, HTTPS for bound hosts, a changeset and a signed receipt for each run, a checked clone of a pinned image for each run); and the engine sandbox on macOS (App Sandbox helpers) and Linux (Landlock and seccomp). Every criterion of [ADR 0005](adr/0005-the-command-sandbox.md) is measured on the product and met. Since then:

| What | ADR |
|---|---|
| The `vm` and `native` names | [0021](adr/0021-the-vm-and-the-native-sandbox.md) |
| A workspace made on first use, through workroom (it replaced the offer of one, which was proposed here) | [0023](adr/0023-a-workspace-made-on-first-use.md) |
| Step 3: the sandbox session with live output; ignored paths out of the review, with `review` | [0024](adr/0024-the-sandbox-session.md), [0025](adr/0025-ignored-paths-out-of-the-review.md) |
| Step 4: the default policy | [0026](adr/0026-the-default-policy.md) |
| Step 5: a command never waits for input | [0027](adr/0027-a-command-never-waits-for-input.md) |
| Step 6: a denied host names the policy line to add (not a denied folder) | [0028](adr/0028-a-denial-names-the-policy-line.md) |
| Step 7: the libc measured; a glibc base from Wolfi; the agent as the first process | [0029](adr/0029-a-glibc-base-image.md) |
| Step 8: toolchain packs (Node, Go, Rust) and the C compiler pack (first Zig, now gcc); ADR 0014's criteria met again | [0022](adr/0022-toolchain-packs.md), [0030](adr/0030-toolchain-packs-as-built.md), [0031](adr/0031-the-c-compiler-pack.md), amended by 0042 to 0045 below |
| Step 9: the image fetched on first use, through the packs' mechanism (the release is not published) | [0032](adr/0032-the-image-fetched-on-first-use.md) |
| Step 11: a terminal in the guest, `ampoule vm shell`; a whole harness runs in the guest, with ampoule as the sandbox only | [0033](adr/0033-a-terminal-in-the-guest.md), [0038](adr/0038-a-whole-harness-in-the-guest.md) |
| Step 12: a host port as a grant | [0034](adr/0034-a-host-port-as-a-grant.md) |
| The guest's proxy port off 8080: 27631 by default, set by the policy's `proxy_port`, given to the guest at boot | [0037](adr/0037-the-proxy-port-as-a-setting.md) |
| Host patterns (`*.name`), and `*` for a user who takes the risk; a plain HTTP request goes to port 80 only; a name that resolves to a private address is refused | [0035](adr/0035-host-patterns-through-the-relay.md), [0036](adr/0036-any-host-pattern.md), [0010](adr/0010-https-through-the-relay.md) |
| Many worlds at once: measured before anything is added; a VM run reports the memory its world held; concurrent builds measured | [0039](adr/0039-many-worlds-at-once.md), [0040](adr/0040-a-vm-run-reports-its-worlds-memory.md), [0041](adr/0041-many-worlds-at-once-building.md) |
| Toolchain versions resolved on the user's machine and pinned in a lock beside the policy: `ampoule toolchain lock` (node, go, rust); the receipt says whether a pack was resolved here | [0042](adr/0042-toolchain-versions-resolved-on-the-users-machine.md) |
| A pack is a read-only erofs disk image in the store (written by `ampoule-erofs`, stamped, checked against its SHA-256), attached to the guest as a block device the agent mounts; the receipt names the image digest. The task of ADR 0014's spike 1 went from 57% slower than the host with a virtio-fs mount to faster | [0043](adr/0043-toolchain-packs-as-read-only-disks.md) |
| A read-only grant of at least 1,000 files averaging under 256 KiB is a disk, written when the run starts and removed when it ends; the receipt says `share` or `disk` | [0044](adr/0044-read-only-grants-as-disks.md) |
| The C compiler pack is gcc from Wolfi's packages (an `apk` layout, an `omit` row, wrapper scripts), in place of Zig: the task takes 20 s, not 27 s | [0045](adr/0045-a-gcc-pack-in-place-of-zig.md) |
| Step 1: the organisation's plan's facts about ampoule brought up to date | (organisation) |
| Step 24: a Unix socket in the native sandbox, a socket-only program has no TCP; Linux run folders owner-only; a service's process id | [0046](adr/0046-a-unix-socket-in-the-native-sandbox.md), [0047](adr/0047-a-service-names-its-process.md), [0048](adr/0048-standard-error-to-the-callers-file.md) |

### 1.2 What the organisation's plan and positioning note ask of ampoule

Read on 2026-12-05 (`docs/design/chrysopoet_plan.md` and `docs/design/positioning.md` in the organisation's repository):

1. **A sandbox for each sandbox session.** The positioning note names "a command sandbox for each session" as the outside view's third project, and gives the changes model as its main benefit for a user: reads inside the world need no approval, and **writes are reviewed once, as a diff, at the end**. A run is one command in a VM of its own ([ADR 0004](adr/0004-the-sandbox-mechanism.md)): an agent that runs forty commands boots forty guests (153 ms each, [ADR 0013](adr/0013-the-command-sandbox-against-its-criteria.md)) and gets forty changesets, each against a fresh copy. Built by step 3.
2. **A golden path with no policy file.** The plan's standalone example was a single line (`ampoule run --read ./src --write ./out --no-network -- <command>`), while `sandbox run` needed a policy file and the policy needed an image digest. Built by step 4.
3. **The plan's facts about ampoule were out of date** (its row said the sandbox was not started), and its decision 19 (copy-on-write sandboxes in v1) was settled by ADR 0004. Done by step 1. The positioning note's row on ampoule still speaks of the relay as planned; that is the owner's analysis to update.
4. **What this machine cannot do:** see section 5.

### 1.3 Not verified

- The VM sandbox on Linux and on Windows (`crosscheck` builds and lints Windows, and runs the Linux tests in a container without KVM).
- The fetch of the image from the release (not published).
- x86-64 (nothing pinned for it).
- The disks (packs and grants) on a Linux host and on Windows: the writer is pure Rust and builds and lints on Windows, and its tests run on Linux in a container, but no guest with a disk was run there. The non-UTF-8 name cases run on Linux only, since APFS refuses such names.
- A cold read of an image from a slower disk than this Mac's SSD (ADR 0043).
- The local test groups' time limits were not measured when steps 3 to 12 were built: the workspace's tests take about a minute, the real-VM tests about two (more when the packs are fetched from the network, which belongs to the 1-hour group).

### 1.4 What is left of ADRs 0042 to 0045

All four are built and approved. What they leave, in the order it would be done:

| # | What is left | Why | Needs |
|---|---|---|---|
| 1.4.1 | **Publish the image release** `image-3d009f5996fb` (item 5.1.1). The agent changed (its forwarder sends each write at once), so the image has a new digest and archive in `image/lock`; the URL it names is not published | A machine without the image needs Docker and `image/build` until then | The owner |
| 1.4.2 | **Resolve `gcc` on the user's machine.** `toolchain lock gcc@X` answers `toolchain_unknown`; only `gcc@16.2.0` of the shipped catalog works. ADR 0045 said the lock command would resolve it | It needs a resolver of Wolfi's package index (the dependencies of a package, each file's SHA-256), or `apk` itself | An ADR amending 0045, and a decision on whether a resolver is written or `apk` is run |
| 1.4.3 | **A kept tool for the gcc pack's rows.** They were made with one-off commands (`apk fetch --recursive` in the image's resolver container, a SHA-256 of each file, the tree digest) | A new gcc version means doing it again by hand | The owner's go-ahead to keep a tool, with tests |
| 1.4.4 | **Cache the image of a read-only grant** by a fingerprint of its folder, as the guest image's stamp does ([ADR 0015](adr/0015-the-image-check-with-a-stamp.md)) | The real writer took 2.1 s for the 314 MB of vendored crates, against 0.2 s for `mkfs.erofs`, which cuts the net saving of the disk from 5.9 s to about 3.8 s a run. ADR 0044 deferred a cache until measured to matter; this is the measurement | A measurement of where the writer's time goes, and an ADR |
| 1.4.5 | **The root of the guest as a disk.** The task reads the image's files over virtio-fs; a disk root could win more | Named as an open question in ADR 0043 | A measurement and an ADR |
| 1.4.6 | **Thresholds of the grants rule** (1,000 files, 256 KiB on average) rest on three measurements on one Mac | The break-even sits near 400 KiB a file | More folders, and another disk |
| 1.4.7 | **Disks on Linux and Windows hosts** | libkrun has the same call on Linux, which was not tried; Windows has no libkrun path in ampoule | Step 2 and step 22's machines |
| 1.4.8 | **The default memory of a guest.** The task needed 3 GiB and failed with 2; the default policy's 512 MiB is the policy's, not read from the work | Named in ADR 0044 | A decision of the owner |
| 1.4.9 | **Whether a read-only grant is a snapshot or live in the native sandbox.** A disk is a snapshot as the run started; a share, and the native sandbox, are live | Named in ADR 0044 | The owner |
| 1.4.10 | **The spike branch** `pack-disk-spike` (local, unmerged) holds the runner hook that the older measurement specs of `measurements/adr-0042/` use (`AMPOULE_SPIKE_DISKS`, `AMPOULE_SPIKE_SHM`). The product's runner now attaches disks itself | Only the old specs need it | The owner: delete it, or push it |

## 2. What stops a developer today

Read from the code and the READMEs on 2026-12-05, following one developer from install to the review of a day's work. Each item is answered by the step named.

| # | What stops them | Answered by |
|---|---|---|
| 2.1 | **Install.** The image exists only after `image/build`, which needs Docker and the network ([image README](../image/README.md)) | Step 9 |
| 2.2 | **Install.** The runner finds libkrunfw only because it sets `DYLD_FALLBACK_LIBRARY_PATH` to `/opt/homebrew/lib` (`ampoule-krun/src/machine.rs`) | Step 10 |
| 2.3 | **First run.** A run needs a workspace, and `no_workspace` was the error otherwise | [ADR 0023](adr/0023-a-workspace-made-on-first-use.md) |
| 2.4 | **The loop.** The agent protocol has no terminal | Steps 3 and 11 |
| 2.5 | **The loop.** The changeset lists every file the copy changed, including build output | Step 3 |
| 2.6 | **The loop.** Dependencies are fetched again in every run | Steps 17 and 18 |
| 2.7 | **The loop.** The policy needs the registry host names written by hand | Step 16 |
| 2.8 | **The loop.** A denied host is a `403` that the user finds in the receipt afterwards | Steps 6 and 19 |
| 2.9 | **The loop.** Apply is all or nothing and refuses a file that also changed on the host | Step 13, built ([ADR 0063](adr/0063-changesets-per-file-and-as-patches-or-branches.md)) |
| 2.10 | **Approvals.** A harness that acts on the real machine asks its user before each write, command or request, or grants ahead of time and stops at the first action outside the grant. In daily use that question is the largest friction. Inside ampoule's world an action is reversible, so only what leaves the world needs the user | Steps 11 and 14 |
| 2.11 | **Who calls the sandbox.** Common agent harnesses start a new process for each shell command. A sandbox session driven by one process through JSON lines does not fit them as it is | Step 11 |

## 3. Decisions

### 3.1 The owner's choices

Made by the owner on 2026-12-05, from the options with their trade-offs:

| # | Item | Choice |
|---|---|---|
| 3.1.1 | Sandbox session's command | `ampoule vm session`. The glossary term stays *sandbox session*. It replaces `ampoule vm sandbox session`, which is not a verb or a noun-verb pair |
| 3.1.2 | Default policy | The `base` image and no toolchain. The golden path uses a command the base image holds; a toolchain comes only from a policy the user wrote |
| 3.1.3 | Ignored paths that are reviewed anyway | A `review = [paths]` list in the policy |
| 3.1.4 | The libc | Measured first. If official Rust or Node builds fail on musl, the base moves to a glibc distribution; which one (such as Debian slim or Wolfi) is decided in that step's ADR |
| 3.1.5 | A denied host asked about once | The sandbox session writes a question as a JSON-lines event, and its driver answers it. With no answer the request is refused as in step 6 |
| 3.1.6 | First catalog of packs | Rust, Node, Go, and a C compiler pack for crates with C code and cgo |
| 3.1.7 | Where the image is fetched from | This repository's release assets, trusted by the digest in `image/lock` |
| 3.1.8 | libkrun and libkrunfw | A formula in `chrysopoet/homebrew-tap` that depends on their formulae. libkrunfw is not redistributed by ampoule, and no Developer ID is needed |
| 3.1.9 | Where the agent runs | The whole agent in the guest (step 11) |
| 3.1.10 | The first model of the agent in the guest | A local model, through a host port grant (step 12), which moves into phase 3 |
| 3.1.11 | The outbox's first actions | `git push` and opening a pull request. An unrecognised `POST` to an allowed host follows the relay's rules |
| 3.1.12 | Checkpoints | Bounded by count and disk. The agent or the user may go back; the receipt records each return |
| 3.1.13 | Package cache | cargo and npm first, with a size cap and least-recently-used eviction, in `~/.chrysopoet/ampoule/` |
| 3.1.14 | Secrets and the receipt key | The system's keychain behind one port: Keychain on macOS, Secret Service on Linux, Credential Manager on Windows |
| 3.1.15 | Machines | A Linux machine with KVM and a Windows x86-64 machine are available. No Developer ID and no x86-64 machine |
| 3.1.16 | The harness stops asking | A harness used with ampoule does not ask its user to approve an action that ampoule contains (step 11) |
| 3.1.17 | The order | The one in section 4, in phases, as recommended |

### 3.2 Duplicates and contradictions, resolved

The four lists overlapped and disagreed. Where they did, this is what stands:

| # | Duplicate or contradiction | Resolution |
|---|---|---|
| 3.2.1 | Live output appears twice; it was also "when a caller needs it" and "in the first step" | Live output is built with the sandbox session; the PTY with the agent in the guest (steps 3, 11) |
| 3.2.2 | A download on first use, on the host, checked against a digest, for the image and for packs | One download-and-check mechanism serves both (steps 8, 9) |
| 3.2.3 | `policy suggest` appears in three places | One step (16) |
| 3.2.4 | A denial that names the policy line to add appears twice | One rule for a denied host or folder: the error carries the policy line to add (step 6) |
| 3.2.5 | Distribution appears twice | Section 5 and step 10 |
| 3.2.6 | A host folder mounted read-only in the guest appears three times | The package cache, the build cache and the packs share it (steps 8, 17, 18); the build cache's folder comes from workroom (the product principles, local data) |
| 3.2.7 | More image variants vs. packs, not variants | Packs win: more image variants are dropped |
| 3.2.8 | The agent's runtime needs an image variant | The agent's runtime is a toolchain pack |
| 3.2.9 | `policy suggest` proposes "the matching image", but there is one image | It writes the `toolchains` list, the registry hosts and the git host |
| 3.2.10 | The outbox came before its changeset applied as a branch | The changeset as a branch (step 13) comes before the outbox (step 14) |
| 3.2.11 | A denied host asked about "on a terminal", but a sandbox session reads JSON lines on standard input, so it never has one | The question is an event of the sandbox session's protocol (step 19) |
| 3.2.12 | The command `ampoule vm sandbox session` is neither verb nor noun-verb | `ampoule vm session` (3.1.1) |
| 3.2.13 | The default policy's golden path (`vm run -- make test`) needs a toolchain that the base image no longer has | The default policy holds no toolchain; the golden path uses a command the base image holds (3.1.2) |
| 3.2.14 | x86-64 images only; the catalog also has an architecture | x86-64 images and x86-64 packs |
| 3.2.15 | "Which of the pieces to build" was an open question answered in its own decision | Closed by this plan |

## 4. The steps

The order is the owner's (3.1.17); steps 25 to 33 (Phase 7) were added after the cr8 integration and are ordered in section 4.1. It differs from the earlier lists in four places: a command never waits for input comes early (step 5, without it a command in a sandbox session waits until its time limit); a changeset as a branch before the outbox (step 13); the PTY with the agent in the guest (step 11); a host port as a grant moved up for the local model (step 12). Cheap steps that prevent hangs and wasted work come before what depends on them.

### Phase 0: the plan and Linux

**[x] Step 1. The organisation's plan brought up to date.** An organisation change, built. Ampoule's row: the sandbox and the engine sandbox are built; the stage stays incubating. The plan's step 15: the sandbox is built; the next product of that step is `firebox`, which uses the core for engines and the `Confiner` port for their sandbox. Decision 19 is settled: copy-on-write sandboxes are in v1 (ADR 0004), and section 8's "not in v1" loses them. Its standalone example (`ampoule run --read …`) contradicts the default policy and [ADR 0021](adr/0021-the-vm-and-the-native-sandbox.md), and is corrected.

**[ ] Step 2. The VM sandbox's tests run on the Linux machine with KVM,** so Linux behaviour is verified, and every later step is verified there too. Open; it needs the owner to give the way to reach the machine. How the tests reach it is that step's ADR, and whether its group fits the local time limits. The cr8 integration (ADR 0059) adds real-VM tests that need this machine too; step 27's measurements run here as well.

### Phase 1: the sandbox session

**[x] Step 3. The sandbox session, with live output and ignored paths out of the review.** Built ([ADR 0024](adr/0024-the-sandbox-session.md), [ADR 0025](adr/0025-ignored-paths-out-of-the-review.md)).

- **`Sandbox::open(request) -> Session`:** clones the workspace and the image, opens the relay and boots the guest once, as `run` does.
- **`Session::exec(command) -> GuestOutcome`:** runs one command in the same guest, over the same copy, so each command sees what the ones before it wrote. The relay's decisions accumulate.
- **`Session::finish() -> Run`:** stops the guest, closes the relay, and returns one changeset and one signed receipt for the whole sandbox session, which the caller applies or discards. Dropping a sandbox session discards it. `Sandbox::run` becomes `open`, one `exec`, `finish`.
- **The command:** `ampoule vm session --workspace DIR [--policy FILE]` reads commands as JSON lines on standard input and writes each outcome as a JSON line, then the run's document at the end of input. A script or another product drives it without a daemon.
- **Live output:** a long command shows output as it comes. The terminal (PTY) is step 11.
- **Ignored paths stay out of the review.** What the project's ignore rules cover (`target/`, `node_modules/`) stays in the copy for the sandbox session but is not in the changeset shown or applied, unless the policy names the paths in `review` (3.1.3). The changeset keeps its exactness ([ADR 0005](adr/0005-the-command-sandbox.md)) for what it does list. Without it a sandbox session's one diff holds thousands of build files.
- **Criteria:** a second command sees the first one's file; one changeset and one receipt hold every command's changes and decisions; ten commands in one sandbox session cost at most the boot once plus ten commands' own time; Ctrl-C and a time limit end the sandbox session cleanly, as for a run.
- **Consequence:** the run's receipt covers a sandbox session, so its form gains a list of commands. The receipt's version changes, which is allowed before ampoule is public (chrysopoet principles 0006).

**[x] Step 4. The default policy.** Built ([ADR 0026](adr/0026-the-default-policy.md)).

- With no `--policy` and standard input a terminal, `vm run` uses the default policy of [ADR 0005](adr/0005-the-command-sandbox.md): the workspace read-write, nothing else, no host, and the `base` image whose digest this build of ampoule was made with (from `image/lock`), with no toolchain (3.1.2).
- Not flags for grants and hosts. A second way to write a policy would break the rule of one way to do one job; the file stays the one place grants are written.
- The golden path is `ampoule vm run --workspace . -- <command the base image holds>`. The main README shows it when the image is fetched on first use (step 9).

**[x] Step 5. A command never waits for input.** Built ([ADR 0027](adr/0027-a-command-never-waits-for-input.md)). The guest sets non-interactive defaults (`CI=1`, `GIT_PAGER=cat`, `PAGER=cat`, `EDITOR=true`, `GIT_TERMINAL_PROMPT=0`) and closes standard input unless the sandbox session gives a terminal. A command that still reads input is reported with its own outcome, not left to its time limit.

**[x] Step 6. A denial names the policy line to add.** Built for a denied host, not for a denied folder ([ADR 0028](adr/0028-a-denial-names-the-policy-line.md)). One rule: with no terminal to ask, a denied host is a typed error that carries the exact policy line to add, and nothing waits. A read of a host folder the policy does not grant fails in the guest; the outcome should carry the grant line to add, so the next sandbox session has it. That part is not built, because the guest cannot see host paths. Adding a folder to a running guest is not assumed possible (see section 9).

### Phase 2: toolchains and install

**[x] Step 7. The libc measured, before an image is published.** Built ([ADR 0029](adr/0029-a-glibc-base-image.md)): the base moved to a glibc distribution from Wolfi, and the agent is the guest's first process.

**[x] Step 8. Toolchain packs.** Built ([ADR 0022](adr/0022-toolchain-packs.md), [ADR 0030](adr/0030-toolchain-packs-as-built.md), [ADR 0031](adr/0031-the-c-compiler-pack.md)), and changed by [ADR 0042](adr/0042-toolchain-versions-resolved-on-the-users-machine.md), [ADR 0043](adr/0043-toolchain-packs-as-read-only-disks.md) and [ADR 0045](adr/0045-a-gcc-pack-in-place-of-zig.md). The shipped catalog is Rust, Node, Go and a gcc pack (3.1.6), for aarch64; other versions are resolved on the user's machine and pinned in a lock. A pack is a read-only disk image, and the C compiler is gcc from Wolfi's packages, not Zig. [ADR 0014](adr/0014-image-variants-and-a-rust-toolchain.md)'s criteria are met again with the disks: the task of its spike 1 takes 17.3 s through the product (the host, 31 to 33 s in the sittings before, 41.9 s in that one). x86-64 packs wait for an x86-64 machine.

**[x] Step 9. The image fetched on first use.** Built, with the release not published ([ADR 0032](adr/0032-the-image-fetched-on-first-use.md)). `vm run` downloads the image that this build's `image/lock` pins, from a release asset (3.1.7), and checks it against the digest that a run already checks ([ADR 0011](adr/0011-the-image-of-a-run.md)). The digest is the trust, so a download adds no new trust. `image/build` stays for whoever wants to build it. It uses the mechanism of step 8. The download is an exception to "no network in tests": it has a test double that can fail on demand (principles, testing). While this repository is private, fetching its release assets needs GitHub authentication, and until the release is published a machine without the image needs Docker and `image/build`.

**[ ] Step 10. libkrun and libkrunfw installed with ampoule.** Open; it needs the owner's change in another repository. A formula in `chrysopoet/homebrew-tap` depends on the formulae of libkrun and libkrunfw (3.1.8). The runner then needs no library path. ampoule does not redistribute libkrunfw, which settles the licence question left open by [ADR 0004](adr/0004-the-sandbox-mechanism.md). Ampoule is installed through Homebrew; another way to install waits for a Developer ID.

### Phase 3: the agent in the guest

**[x] Step 11. The whole agent in the guest.** Built: the terminal ([ADR 0033](adr/0033-a-terminal-in-the-guest.md)). A whole harness runs in the guest as any program does ([ADR 0038](adr/0038-a-whole-harness-in-the-guest.md), proposed); ampoule provides the sandbox and no harness.

*Where the agent runs.* Two designs fit a harness that starts a process for each command. The owner chose the second (3.1.9).

- **The agent runs on the host and each of its commands runs in the sandbox session's guest.** It needs something that outlives one process: a sandbox session server on a socket, an MCP server, or a shell shim the harness uses in place of its shell. It reopens the rejected daemon, for the harness case only. Rejected by the owner: safety would depend on every tool of the harness being routed into the sandbox session. Reopened only for a harness that cannot run in a guest.
- **The whole agent runs in the guest.** It needs a PTY, the program in the guest (a read-only grant of its folder, or a pack for its runtime), and a way to reach a model. A remote model's key is a secret the relay replaces with a placeholder, so the key never enters the guest. A local model needs a grant to the host's loopback (step 12), which is why the first model is local (3.1.10). Its advantage over a sandbox that only confines commands: no secret in the guest, and one receipt for the agent's whole sandbox session.

*The harness stops asking* (3.1.16). The sandbox is the boundary, so a question per file write, command or request adds friction and no safety. What is left for the user is what leaves the world, and that is decided once: the policy before, the changeset after.

- **Only for what goes through ampoule.** A harness's own file tools write to the host directly, not through its shell. On the host they would act on the real project with no question and no sandbox, so approvals could be turned off only if every tool (files, shell, network) went to the sandbox session; a tool that cannot is left asking, or removed. In the guest every tool runs there, so the harness runs with its approvals off, and nothing is left on the host to bypass.
- **This is the stronger case for the whole agent in the guest.** On the host, running without questions is safe only if every tool of the harness is routed into the sandbox session, which depends on what each harness lets a caller replace, and a tool missed or added in a later release writes to the real project unasked. In the guest the safety does not depend on the harness at all: the boundary is the guest, whatever tools the harness has or gains.
- **How a harness is told to run without approvals** is the harness product's, not ampoule's ([ADR 0038](adr/0038-a-whole-harness-in-the-guest.md)). What ampoule provides is the guest as the boundary, so a harness that asks nothing is safe in it.

*As built.* ampoule is the sandbox only: a harness is a program of another product, and ampoule provides what any program needs in the guest, all already built: a read-only grant for the program, a granted host port for a local model ([ADR 0034](adr/0034-a-host-port-as-a-grant.md)), the relay and placeholders for a remote one, one changeset and one receipt ([ADR 0038](adr/0038-a-whole-harness-in-the-guest.md)). A real-VM test runs a generic program from a read-only grant. Crush was tried as the harness, with a fake model server and with a real model on llama.cpp and on MLX (Qwen3.6-35B-A3B on both), to show that it works; it is not part of ampoule. The guest's proxy port is no longer 8080, where `mlx_lm.server` listens by default ([ADR 0037](adr/0037-the-proxy-port-as-a-setting.md)).

**[x] Step 12. A host port as a grant.** Built ([ADR 0034](adr/0034-a-host-port-as-a-grant.md)). A policy may name a host port (`ports = ["127.0.0.1:5432"]`), such as a development database or a local model server, which the guest reaches over its connection to the host. Nothing on the host's loopback is reachable without it. The guest's own loopback needs nothing: a server the agent starts in the guest is reached by its tests there. A port is a grant of everything that listens there, and a database's port is its data, so the service must be able to bear it. The relay's host rules ([ADR 0035](adr/0035-host-patterns-through-the-relay.md), [ADR 0036](adr/0036-any-host-pattern.md)) do not apply to it: a granted port is carried as a socket to the host's loopback, not through the relay, so it is granted only by its `ports` line.

### Phase 4: review and actions that leave the world

**[x] Step 13. A changeset as a patch or a branch.** Built ([ADR 0063](adr/0063-changesets-per-file-and-as-patches-or-branches.md), which amends [ADR 0009](adr/0009-the-sandbox-command.md) and [ADR 0053](adr/0053-a-kept-copy-applied-and-reverted-many-times.md)). An apply writes each path on its own: a conflict is refused and named, and the others are written. A bulk revert leaves a conflict for the person to name. There is no automatic merge: `ampoule kept patch` and `ampoule kept branch` give the changes to the user's own tools, for a project in git.

**[ ] Step 14. The outbox for actions that leave the world.** Open. `git push` and opening a pull request first (3.1.11); publishing a package and deploying later. They are refused in the guest with a typed error the agent reads ("queued for the user"), and listed in the sandbox session's outcome. At the end the user sees the changeset and the queued actions together, and approves them in one step; the host carries them out with the user's own credentials, and a push becomes the changeset applied as a branch (step 13) and pushed. The receipt names each. An unrecognised `POST` to an allowed host follows the relay's rules like any request.

**[ ] Step 15. Checkpoints in a sandbox session.** Open. After each command the sandbox session keeps a clone of the copy, so the user or the agent can go back to the state after any step without starting again. Undo after replaces approve before. Clones are cheap on APFS ([ADR 0016](adr/0016-a-workspace-read-by-several-threads.md)). How many are kept is bounded by count and disk, and the receipt records each return (3.1.12).

### Phase 5: network and caches

**[x] Host patterns ([ADR 0035](adr/0035-host-patterns-through-the-relay.md), [ADR 0036](adr/0036-any-host-pattern.md)).** Built. A policy's `hosts` entry is a name, a suffix pattern such as `*.github.com`, or `*`, which the user writes to allow every host and takes the risk of. Private and special addresses are refused whatever the policy says, and a secret goes only to named hosts. The receipt records the entry that allowed each host and the address it reached. Step 16's registry hosts and step 17's cache use these patterns.

**[ ] Step 16. `policy suggest`.** Open. `ampoule policy suggest` reads the project (`Cargo.toml`, `package.json`) and prints a policy file: the `toolchains` list ([ADR 0022](adr/0022-toolchain-packs.md), where the sources of a version are), the registry hosts and the git host. The user reads and saves it. Deny by default holds: a policy is proposed from the project, never granted from it, and nothing is granted that the user did not write down. A git token is a placeholder secret bound to the git host ([ADR 0010](adr/0010-https-through-the-relay.md)); SSH remotes do not pass through an HTTP relay, so it proposes the HTTPS form of a project's remote.

**[ ] Step 17. The package cache.** Open. A per-user cache for the common registries, cargo and npm first (3.1.13), filled through the relay and mounted read-only in the guest (a folder of many small files is given as a disk by [ADR 0044](adr/0044-read-only-grants-as-disks.md)'s rule, which the measurements show to be faster than a share), so dependencies are fetched once, and a later sandbox session needs no registry host in its policy. It has a size cap and least-recently-used eviction, in `~/.chrysopoet/ampoule/`. A cache holds only what the relay allowed ([ADR 0010](adr/0010-https-through-the-relay.md), [ADR 0020](adr/0020-https-inspection.md)), and the receipt names a cache hit.

**[ ] Step 18. The build cache.** Open. A per-workspace folder for build output, from workroom, is mounted in the copy, so a second sandbox session builds incrementally. It is outside the changeset by the rule of step 3.

**[ ] Step 19. A denied host asked about once.** Open. In a sandbox session, the first request to a host the policy does not allow pauses: the sandbox session writes a question as a JSON-lines event, and its driver answers (3.1.5): allow for this sandbox session, allow and write into the policy file, or refuse. The choice is in the receipt ([ADR 0019](adr/0019-signed-receipts.md)). With no answer, the request is refused as in step 6, and nothing waits.

**[ ] Step 20. A guest port shown on the host.** Open. A sandbox session may forward a port of the guest to the host's loopback, so the user opens the agent's development server in a browser. Bound to `127.0.0.1` only.

**[ ] Step 21. Requests decided by method, off by default.** Open. A policy may allow `GET` and `HEAD` to any host while every other method goes only to its allowed hosts, so reading documentation needs no grant. A `GET` can still carry the workspace's content out in its URL, though no secret, since secrets are not in the guest, so turning it on is a line the user writes.

### Phase 6: Windows and the keychain

**[ ] Step 22. The native sandbox on Windows.** Open. Its ADR first (AppContainer with a job object is the candidate, [ADR 0002](adr/0002-how-the-sandbox-mechanism-is-chosen.md)), built and tested on the Windows machine. It depends on no step above, so it may run beside phases 3 to 5.

**[ ] Step 23. Secrets and the receipt key in the system's keychain.** Open. One port, one adapter for each system (3.1.14): Keychain on macOS, Secret Service on Linux, Credential Manager on Windows. macOS first, which this machine can test.

**[x] Step 24. A Unix socket in the native sandbox.** Built ([ADR 0046](adr/0046-a-unix-socket-in-the-native-sandbox.md), with [ADR 0047](adr/0047-a-service-names-its-process.md) for a service's process id). A program serves on a socket in an owner-only folder and nothing else; Linux run folders are owner-only. Verified on this Mac and in the Linux container; Windows has no native sandbox.

### Phase 7: from the cr8 integration

Found while cr8 was moved into ampoule's VM (cr8 ADRs 0058 to 0062). Each step is open and needs its ADR first, with a field check and measurements in ledgerbook.

**[ ] Step 25. Named worlds in the library.** cr8 keeps its own registry of worlds (`<home>/.cr8/worlds`, a key mapped to a kept copy) and its own propose-and-accept flow for a toolchain question. Any caller needs the same. Add `world(key)`, `list` and `gc` to `ampoule-vm`, and an `ephemeral` flag so a world the caller discards is collected. Today the cr8 eval leaves one ampoule workspace per VM run. **Criteria:** after a 20-run eval, no ephemeral workspace is left; the registry rule is in one place, and cr8 holds no copy of it.

**[ ] Step 26. A typed host channel over the host socket grant.** ADR 0054 grants a host Unix socket, and cr8 hand-wrote JSON lines over it. A Nagle delay then cost about 125 ms per step until the carrier fix (ampoule #64, ADR 0058). A framed, ordered, cancellable channel in `ampoule-vm` removes that class of bug for every caller. It carries bytes and holds no harness. **Criteria:** a round trip of a small message; a regression test for the Nagle delay; a fuzz test of the frame parser, since it reads untrusted input.

**[ ] Step 27. Boot cost measured, then judged.** A VM reaction spends about 0.2 s on boot. A server start is 1.78 s under ampoule against 0.40 s under `sandbox-exec`, and its cause is unmeasured (a guess: the cloned model loses the page cache). Measure boot, the page cache of a cloned model, and the server start separately, with their spread. Only then decide on a warm snapshot forked per world (see [ADR 0039](adr/0039-many-worlds-at-once.md)). **Criteria:** each part's share is recorded; the decision is taken on the measured share.

**[ ] Step 28. Guest memory returned to the host.** An idle world holds 125 MiB, and `cargo test` peaks at 550 MiB (ampoule's own footprint measure). Free-page reporting or a balloon would return unused memory when many worlds run at once ([ADR 0039](adr/0039-many-worlds-at-once.md)). Check what libkrun supports first, then measure before any change.

**[ ] Step 29. A toolchain check that dry-runs the project.** Three gaps surfaced late in the cr8 integration: a missing linker ([ADR 0060](adr/0060-rust-brings-its-linker.md)), a BusyBox `arg0` bug, and a pack that was not detected. `ampoule policy check` runs the project's build or test command in a world with the policy, and names the missing pack, host or linker before a long run. Extend the detectors (Python, CMake, Node version) under ADR 0059's rule: the policy is proposed from the project, never granted from it. **Criteria:** each of the three gaps is named by the check.

**[ ] Step 30. Denied network attempts in the receipt.** Hosts are a fixed list with no live asking, so a denied host fails silently in the guest. The receipt records each denied attempt (host, time, count), and the caller can then say which line to add, as step 6 does for a host. The receipt also becomes a record of what an agent tried. **Criteria:** a denied request appears in the receipt, tested with a fake host.

**[ ] Step 31. Per-path invalidation of the guest's cache.** [ADR 0057](adr/0057-the-guest-forgets-its-cache-after-a-host-change.md) works around libkrun's cache with `drop_caches` before each command after a host change (+111 ms). Find per-path invalidation, or a cache option in a newer libkrun (a field check first). **Criteria:** a file replaced by rename is seen by the next command with no full drop, measured.

**[ ] Step 32. Image digests without a re-pin in each consumer.** Rebuilding the image forced digest edits in ampoule and in cr8 (`d7417931…` to `3d009f59…`). Options: a named channel, a lock the library reads, or a version given in the policy. **Needs the owner's decision**, recorded in an ADR. It is linked to step 5.1.1 (publishing the release).

**[x] Step 33. Field check and comparison of the VM sandbox.** Done first, as its principle asks. The field check (published sources, not installed): Docker Sandboxes and container-use leave apply, revert and conflicts to git; yoloAI and Shepherd have diff, apply and discard steps of their own; microsandbox documents no apply step; E2B is cloud-only. Git alone does per-path apply, revert and conflict refusal, so the kept copy is not unique. Measured with ledgerbook (`tools/keptcopy` in the organisation's repository, 96 runs, measurement `kept-copy`): ampoule passes apply, revert, conflict refusal and work in a folder with no git repository (12 of 12 each); git passes the first three (24 of 24 each) and fails outside a repository (0 of 24). So the claim is narrowed to working without git. Capturing writes the agent did not report is not measured. Measured with ledgerbook (`tools/runcompare` in the organisation's repository, measurements `boot-cost` and `build-overhead`): the VM boots in 290 ms median (host 28 ms, Apple `container` 586 ms); a 400-module build takes 6% longer in the VM than on the host, within the noise (container 22%). The 1.09x from cr8's coding eval (its ADR 0059) is consistent with this for short tasks; that eval used long LLM-driven reactions, which were not repeated here. Not measured: Docker Sandboxes, microsandbox, E2B, Shepherd, yoloAI; one machine and one build workload.

### 4.1 The order of what remains (recommended)

Built: steps 1, 3 to 9, 11, 12 and 24, and host patterns.

1. **Section 1.4 and step 5.1.1:** publish the image release, then the leftovers of ADRs 0042 to 0045 (`gcc` resolution, the kept tool, the grant cache).
2. **Steps 33, then 25 and 26:** the field check first, since it may change the other two; then named worlds and the typed channel, which remove cr8-side code.
3. **Steps 13 to 15:** a changeset as a patch or a branch; the outbox; checkpoints.
4. **Steps 29 and 30:** the toolchain check and denied attempts in the receipt. Both are cheap and find problems before a run.
5. **Steps 16 to 21:** `policy suggest`; the package cache; the build cache; a denied host asked about once; a guest port on the host; requests by method.
6. **Steps 27, 28 and 31:** boot cost, guest memory, and cache invalidation, each measured before any change.
7. **Step 23:** secrets and the receipt key in the keychain.
8. **Steps 2 and 22** as soon as the machines are reachable; step 22 can run beside the others. **Step 10** when the owner allows the tap change.
9. **Step 32:** the digest channel, once the owner decides.

## 5. What needs the owner, a machine or a release

### 5.1 What needs the owner first

| # | Step | Why | What it unblocks |
|---|---|---|---|
| 5.1.1 | Publish the release `image-3d009f5996fb` with the archive `image/build` writes (`rootfs-aarch64.tar.gz`, SHA-256 `38bd5f8b…`), and decide whether the repository is public, or how the release is reached while it is private | Publishing is outward-facing; a private repository's assets need sign-in | The real fetch of step 9, and the one-line golden path in the main README (step 4) |
| 5.1.2 | Give the way to reach the Linux machine with KVM (step 2) and the Windows machine (step 22) | A loop on this Mac cannot reach them | Linux behaviour verified; the native sandbox on Windows |
| 5.1.3 | Allow the change in `chrysopoet/homebrew-tap` (step 10) | Another repository | Install with Homebrew, libkrun and libkrunfw with it |
| 5.1.4 | An x86-64 machine | Packages, digests and packs for x86-64 | x86-64 images and packs |
| 5.1.5 | Update the positioning note's row on ampoule (the relay is built) | The owner's analysis | A current position |

### 5.2 Waiting for a machine or a release

| # | Work | Waits for |
|---|---|---|
| 5.2.1 | The command sandbox run on Linux (KVM), so Linux is verified, not only built | The Linux machine with KVM, reached over SSH, or a CI runner with nested virtualisation (a decision of its own, ADR 0004) |
| 5.2.2 | VM sandbox commands on Windows | A libkrun release with its Windows backend, and a Windows x86-64 machine with the Windows Hypervisor Platform (ADR 0004) |
| 5.2.3 | The native sandbox on Windows | Step 22's ADR, and the same Windows machine |
| 5.2.4 | x86-64 images and packs | An x86-64 machine to pin their packages and digests ([ADR 0006](adr/0006-the-guest-image-is-reproducible.md), ADR 0014) |
| 5.2.5 | The native sandbox's GPU grants on Linux | A Linux host with a GPU ([ADR 0018](adr/0018-the-engine-sandbox-on-linux.md)) |
| 5.2.6 | A download of ampoule outside the tap | A Developer ID and notarisation; not needed while the tap is the way to install |

### 5.3 When a caller needs them

- Removing a large copy in the background ([ADR 0016](adr/0016-a-workspace-read-by-several-threads.md)'s open question).
- Chunked request bodies over inspected HTTPS ([ADR 0020](adr/0020-https-inspection.md)'s open question).

## 6. Criteria, set before the work

Measured with ledgerbook on one task (a real change to a Rust project and to a Node project), against running the same commands on the host:

| # | Measure | Target |
|---|---|---|
| 6.1 | Steps from a machine with only ampoule installed to the first result | 2: install, run |
| 6.2 | Seconds from install to the first result, with the image download | recorded, with its spread |
| 6.3 | Files in the review after a build | the files the task changed, not the build output |
| 6.4 | Second sandbox session's build time against the first, same project | within 20% of the host's incremental build |
| 6.5 | Network requests to registries in a second sandbox session | 0 for cached packages |
| 6.6 | A secret's value in the guest's memory or disk, with the whole agent in the guest | 0 hits, as in [ADR 0013](adr/0013-the-command-sandbox-against-its-criteria.md) |

## 7. Consequences

**Positive**

- 7.1. One list and one order, with no item stated twice and none that contradicts an approved decision.
- 7.2. An agent runs a whole task in one world, pays one boot, and its user reviews one diff, which is the benefit the positioning note names.
- 7.3. The sandbox can be tried with one line and no file; a developer reaches a first result with one install and one command, and reviews the changes they care about in tools they already use.
- 7.4. The network grants are written once or answered once, not rediscovered from a `403`.
- 7.5. The agent runs whole in the guest with a local model: no secret and no remote service is needed for the main path, and the secret handling, which sets ampoule apart, is the way an agent is used.
- 7.6. Cheap steps that prevent hangs and wasted work (step 5, the libc measurement) come before what depends on them, and Linux behaviour is verified from phase 0, not only built and linted.
- 7.7. The owner sees in one place what is built, what waits for them, and the order proposed for the rest.

**Negative**

- 7.8. The image fetch (step 9) makes the first run need the network, and the release asset a place to keep and sign. While the repository is private, it needs GitHub authentication, and until the release is published a machine without the image needs Docker and `image/build`.
- 7.9. Hiding ignored paths (step 3) hides files the user did not ask to see: a changed ignored file is not reviewed, so the policy can name paths that are reviewed anyway (`review`).
- 7.10. The package cache (step 17) holds downloaded code between sessions, a new thing to bound, clear and verify.
- 7.11. A denied host asked about once (step 19) asks a question during a run, which a script must never wait on; with no answer it is refused.
- 7.12. Requests by method (step 21), when turned on, opens a channel out of the world through URLs; that is why it is off by default.
- 7.13. A host port grant (step 12) lets the guest reach a service on the host, which the service must be able to bear.
- 7.14. The outbox (step 14) needs each outward action recognised in the guest (git, package publishers); one it does not recognise goes through the relay's rules as any request does.
- 7.15. Checkpoints (step 15) keep clones of the copy during a sandbox session, which costs disk for a large workspace, and the agent may go back without the user, so the receipt, not the user, is what records it.
- 7.16. The libc measurement (step 7) could change the base image and its build script ([ADR 0006](adr/0006-the-guest-image-is-reproducible.md)).
- 7.17. Ampoule is installed through Homebrew; another way to install waits for a Developer ID.

## 8. Alternatives considered

- 8.1. **A warm pool of booted guests instead of sessions.** Rejected by [ADR 0004](adr/0004-the-sandbox-mechanism.md): an idle guest holds its memory, it does not give one diff for many commands, and a boot is 153 ms.
- 8.2. **A daemon that keeps sessions between invocations of the command,** so a shell calls `ampoule` once per command. Rejected for now: a long-lived process to manage, and the JSON-lines sandbox session gives scripts the same with none. Reopened only for a harness that cannot run in a guest (step 11).
- 8.3. **Flags for grants and hosts** (the old plan's example), instead of `policy suggest` and the denied-host question. Rejected: a second way to write a policy.
- 8.4. **Allowing the registries of the detected project without a proposal.** Rejected: it grants a network that no one wrote down.
- 8.5. **Docker as the way to get the image.** Rejected: it keeps the first run's dependency that step 9 removes.
- 8.6. **The agent on the host with its commands in the guest.** Rejected by the owner (step 11).
- 8.7. **The other options of each choice in 3.1:** keeping `vm sandbox session`, a default policy from `policy suggest`, no `review` override, Alpine with musl builds or a compatibility layer, asking on `/dev/tty`, a smaller or larger first catalog, a separate public store or an explicit fetch step, shipping libkrun beside the binary, a remote model first, queueing every `POST`, only the user going back, pip from the start, a file for secrets. Weighed on 2026-12-05 and not chosen.
- 8.8. **Going on without stopping.** Not taken: the loop's own rule is to stop and ask when what it can build is done or when it cannot go on well in one session; every remaining step is still in order above.

## 9. Open questions

For the owner:

- 9.1. The release (publish now, and how while the repository is private), the access to the Linux and Windows machines, and the change in the tap repository (section 5.1).

Decided in each step's ADR:

- 9.2. **The field check of the sandbox's alternatives** was done in step 33 for the kept copy and the boot cost. Docker Sandboxes, microsandbox, E2B, Shepherd and yoloAI were not run here; each step's ADR does the check for its own question. A field check of the harnesses is the harness product's.
- 9.3. **Which harness the agent in the guest serves first** (step 11). Not ampoule's: it is the sandbox and provides none ([ADR 0038](adr/0038-a-whole-harness-in-the-guest.md)). The harness product decides.
- 9.4. **How the tests reach the Linux machine** (step 2), and whether its group fits the local time limits.
- 9.5. **Whether libkrun can add a shared folder to a running guest** (step 6, a denied folder). Not checked.
- 9.6. **The bounds** of checkpoints (step 15) and of the package cache (step 17).
- 9.7. **Tests that need Docker or a browser** in the guest: a headless browser could be a toolchain pack ([ADR 0022](adr/0022-toolchain-packs.md)); Docker in the guest is a decision of its own.
- 9.8. **Whether the VM sandbox is macOS and Linux only.** libkrun has no Windows backend yet (5.2.2), so Windows would have no VM sandbox. Decide, and record it in the compatibility principles. The owner decides.
- 9.9. **Which digest channel the image uses** (step 32). The owner decides.

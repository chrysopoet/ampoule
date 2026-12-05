---
number: 0006
title: "The guest image is a folder built reproducibly by a script in this repository"
type: piece
status: Approved
date: 2026-12-05
amends: [0005]
needs: [0004, 0005]
---
# ADR 0006: The guest image is a folder built reproducibly by a script in this repository

## Context

[ADR 0005](0005-the-command-sandbox.md) says the guest image is built by a script from a pinned Docker image, and that ampoule refuses an image whose digest is not the pinned one. Three things were left open: where the script lives, what the image is, and how one digest can hold for every user. A disk or a folder built from Alpine packages differs from one build to the next, by timestamps and by the order of files, so a pinned digest would fail on every machine but the author's.

What was found:
- **libkrun takes the guest's root as a folder,** which the guest sees over virtio-fs ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)). A disk image is not needed. The folder is cloned for each run, as the workspace is.
- **A tree can be made reproducible.** A check on 2026-12-05 on arm64: Alpine 3.22's minirootfs and `make` with its 16 dependencies, installed into a folder inside a container, then written as a tar with sorted paths, owner 0, a fixed modification time and no access or change times. Two builds, started two seconds apart, gave the same SHA-256 (`34a95069…b7d1`). The check does not cover the agent, which does not exist yet.
- **The repository goes public and must build alone** (project principles, product development). A script in the organisation's `tools/` would not be there for someone who clones ampoule.

## Decision

- **The script is `image/build` in this repository,** with its own README. It needs Docker and the network, and runs every step in a container, so the host's tools do not matter.
- **The image is a folder, and its identity is the SHA-256 of a canonical tar of it:** paths in byte order, owner and group 0, a fixed modification time, no access or change times, one pinned `tar` (the one in the pinned builder). The same folder always gives the same digest, on any host.
- **Every input is pinned in `image/lock`,** a file in the repository:
  - the builder container's image digest, and the Rust toolchain's;
  - the minirootfs archive, by SHA-256;
  - each package file (`.apk`), by name and SHA-256;
  - the agent's source, which is in this repository, with `Cargo.lock`;
  - the image's own digest, for each architecture.
- **The build checks every download against the lock before it uses it,** and fails loudly with the name of the file when one differs or is gone. It never takes "the latest" of anything.
- **The agent is built to be reproducible:** a locked toolchain, `--locked`, paths remapped, symbols stripped, a fixed `SOURCE_DATE_EPOCH`.
- **The build ends by comparing the digest with the lock.** A different digest fails the build and prints both. Updating a pin is one change to `image/lock`, reviewed like code.
- **One digest for each architecture.** An arm64 image and an x86-64 image are different folders. The lock holds both.
- **ampoule refuses an image whose digest is not the one in its lock** (`image_mismatch`, [ADR 0005](0005-the-command-sandbox.md)). Where and when it checks is open below.
- **The toolchain in the image** is still the caller's choice, as in ADR 0005. A toolchain added to the image is pinned the same way, as more entries in the lock.

### Criteria

- **Two builds on one machine, at different times, give the same digest.** A test builds twice and compares. It needs Docker and the network, so it is in the local 30-minute group.
- **A changed input fails the build:** a test with one byte of a pinned archive changed, and with a file removed, checks that the build stops and names it.
- **The digest function is tested without Docker,** on small folders: the same files in a different creation order, with different timestamps, give one digest; one changed byte, one renamed file or one changed mode gives another.

## Consequences

**Positive**
- One digest holds for every user, and `image_mismatch` means the image is not the one reviewed.
- An update to the image is a reviewed change of the lock.
- The image needs no disk-image tooling, and is cloned like the workspace.

**Negative**
- Pinning every package file costs a lock that has to be kept up to date, and a mirror that drops an old package breaks the build until the lock is updated. The build says which file.
- Two architectures mean two digests to keep, and the x86-64 one cannot be checked on an arm64 machine except under emulation.
- The agent's reproducibility is a requirement until it is shown by the test above.

## Alternatives considered

- **Pin the inputs and record the digest of what each user builds in a manifest.** It detects a change after the build, but two users hold two different images, so nothing says which one was reviewed. Rejected.
- **A disk image (ext4).** Reproducible only with a fixed UUID, hash seed and timestamps, and libkrun does not need one. Rejected.
- **Nix or Bazel for the build.** They give reproducibility, and add a large tool to a repository that needs only a tar and a lock. Rejected for now.
- **An OCI image pulled by digest.** It pins the layers, not the folder ampoule uses, and needs a registry at run time. Rejected.
- **The script in the organisation's `tools/`.** Rejected: the repository goes public and must build alone.

## Open questions

- **When the digest is checked.** Hashing the folder on every start costs time that is not measured. The choices are every start, after a build or an install and when asked, or a stored result that is valid until a file's change time moves. Measured with ledgerbook with the first image, then decided.
- **Which toolchains the image ships** and how a caller adds one (ADR 0005).
- **Where the pinned package files are kept** if a mirror drops them: a copy in a release of this repository, or none until it happens.
- **The x86-64 digest** needs a build on that architecture, or under emulation, to put in the lock.

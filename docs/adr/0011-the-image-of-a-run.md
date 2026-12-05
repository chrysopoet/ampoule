---
number: 0011
title: "The image of a run: cloned for each run, and checked against its digest before it boots"
type: piece
status: Approved
date: 2026-12-05
amends: [0006, 0008]
needs: [0004, 0005, 0006, 0008]
---
# ADR 0011: The image of a run: cloned for each run, and checked against its digest before it boots

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0004](0004-the-sandbox-mechanism.md) gives each guest a root disk that ampoule clones for each run, and [ADR 0005](0005-the-command-sandbox.md) says ampoule never writes to the image and refuses one whose digest is not the pinned one (`image_mismatch`). Neither holds in the code:

- **The guest boots the image folder itself.** The runner gives libkrun the shared folder as the guest's root, over virtio-fs, read-write. A test showed that a command writes to it: `echo evil > /etc/evil` in one run left `/etc/evil` in the image on the host, so every later run, in every workspace, starts from the changed image.
- **Nothing checks the digest.** `image_mismatch` has no row in the error table. [ADR 0006](0006-the-guest-image-is-reproducible.md) left open when to check, to be measured with the first image.
- **The digest cannot be computed by ampoule.** ADR 0006 defines it as the SHA-256 of a canonical tar written by the pinned builder's GNU tar. Writing the same bytes in Rust means copying GNU tar's pax format, which is fragile, and running the builder at each start needs Docker.
- **A hash function is a dependency the project has not chosen** ([ADR 0008](0008-the-sandbox-run-and-its-receipt.md)).

What was measured, with ledgerbook (measurement `image-digest`, workspace `ampoule`, 20 runs per cell, on the developer's Mac), for a Rust digest of a folder's files, modes and links:

| Tree | `sha2` 0.10, one thread | `sha2` 0.11, one thread per processor |
|---|---|---|
| The image (9 MB, 523 entries) | median 50.6 ms (44–51) | median 31.9 ms (26–38) |
| A Rust toolchain (336 MB, 4,813 entries) | median 712 ms (699–718) | median 145 ms (140–165) |

`sha2` 0.10 uses the processor's SHA instructions on arm64 only with its `asm` feature, which compiles C; 0.11 uses them without it.

## Decision

### Each run boots a clone of the image

- **A run clones the image folder** with the run's `Cloner`, beside the workspace's copy, and the guest's root is the clone. The image folder is never given to a guest.
- **The clone is removed when the run ends,** whatever happened, as the workspace's copy is. What a command wrote outside its grants is lost with it.
- A clone that fails is `workspace_clone_failed`, and its detail names the image.

### Each run checks the clone's digest before it boots

- **The core has a port, `Images`,** with one method, `digest(folder) -> String`. `Sandbox::new` takes it with the other ports.
- **`Sandbox::run` reads the digest of the clone,** and boots nothing when it is not the request's `image_digest`. The guest boots exactly what was checked, and nothing can change the clone between the check and the boot but the run itself.
- **A new error code, `image_mismatch`** (exit 1, as ADR 0005's table says), with the digest the request named and the digest found. A folder that cannot be read is `sandbox_unavailable`.
- **Every start is checked.** It costs about 32 ms for the image, and 145 ms for a tree the size of a toolchain. A stored result that is valid until a change time moves (ADR 0006's third option) is not built until a measured image costs more than 100 ms to check.

### The image's identity is ampoule's tree digest

This amends ADR 0006: the identity of an image is no longer the SHA-256 of a GNU tar.

- **The digest is version 1 of ampoule's tree digest:** the SHA-256 of a header line, then one record for each entry in the byte order of its relative path: its kind (folder, file, link), its path, and its permission bits and, for a file, its size and SHA-256; a link has its target and no permission bits, which Linux ignores and macOS sets from the umask. Owners and times are not counted, as before. A device, a socket or a pipe is refused. The format is documented in the crate that computes it.
- **One implementation, used by the build and by the run.** The crate `ampoule-image` computes it and implements `Images`. Its binary, `ampoule-image-digest`, is built in the pinned Rust container by `image/build`, and run on the assembled tree. `image/digest` runs the same binary. The script `canonical-digest` is removed, and the builder's GNU tar no longer defines anything.
- **The lock pins the new digest** for each architecture, and the image's folder is named by it, as before.

### The hash dependency

- **`sha2` 0.11, without its default features,** is a dependency of `ampoule-image` only. The core stays free of dependencies.
- **The receipt still holds the policy, not its digest** ([ADR 0008](0008-the-sandbox-run-and-its-receipt.md)). A digest of the policy would put a hash function and a canonical form of the policy in the core; it stays open.

### Interface

| Item | Is |
|---|---|
| `Images` (core) | `digest(&self, folder) -> Result<String, Error>` |
| `Sandbox::new(cloner, machine, egress, images, expected_build)` | The ports, as references |
| `ErrorCode::ImageMismatch`, `"image_mismatch"` | `Error::ImageMismatch { expected, found }` |
| `ampoule_image::TreeImages` | The adapter of `Images` |
| `ampoule_image::tree_digest(folder)` | The digest, for any caller |
| `FakeImages` (testkit) | Answers a digest it is given, or fails |

### Criteria

- **The defect stays fixed:** a real-machine test (opt-in) runs a command that writes `/etc/evil` and deletes `/bin/ls`; the image on the host is unchanged, and a second run sees neither change.
- **The digest:** unit tests show that creation order and times do not change it; one changed byte, a renamed file, a changed mode, an empty folder or a new link does; a device or socket is refused, and so is a path that is not a folder. The value for a small fixed tree is pinned in a test, so the format cannot change unseen.
- **The check:** with the fakes, a request whose digest is not the clone's is refused with `image_mismatch`, the machine is never asked to boot, and the workspace and image clones are removed.
- **Clean-up:** the image clone is removed after a run that succeeds, and after each failure that the run's tests cover.
- **The build:** `image/build` pins the new digest, and two builds give it (the local 30-minute group, as ADR 0006 says).

## Consequences

**Positive**
- A command can no longer change the image, so one run cannot plant something in the next one.
- `image_mismatch` exists, and a guest boots only the image its policy names.
- The digest is computed by one function in this repository, tested without Docker, instead of by a tar program's format.

**Negative**
- Every run pays for a clone and a digest of the image: about 32 ms for the digest today, more for a larger image.
- The digest changes for every existing image, and every policy names the new one. No backwards compatibility is kept (chrysopoet principles 0006).
- One more crate, and a new dependency.

## Alternatives considered

- **Check the image folder, not the clone.** The folder could change between the check and the clone. Rejected: checking the clone costs the same and checks what boots.
- **A read-only root.** The guest's root user could remount it, unless the host enforces it, and `vinit` makes the grants' mount points in the root. Rejected: a clone for each run is what ADR 0004 decided, and it needs nothing of the guest.
- **Keep the GNU tar digest, and check it with the builder in Docker.** A run would need Docker. Rejected.
- **Compute the GNU tar digest in Rust.** It needs a copy of GNU tar's pax format, which a tar upgrade could break. Rejected.
- **Check only after a build or when asked, with a stored result.** Cheaper for a large image, but a second place that says an image is good. Not built until measured costs need it.
- **`sha2` 0.10 with its `asm` feature.** As fast, but it compiles C, which the Windows cross build would also need. Rejected for 0.11, which needs no C.

## Open questions

- **A digest of the policy** in the receipt, which would put a hash and a canonical form of the policy in the core.
- **Images on a file system that ignores case,** such as APFS by default: a Linux tree with two names that differ only in case cannot be held there. The image today has none; a toolchain added to it is checked when it is added.

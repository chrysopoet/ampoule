---
number: 0015
title: "The image check with a stamp: the image is checked before and after its clone, and hashed again only when it changed"
type: piece
status: Approved
date: 2026-12-05
amends: [0011]
needs: [0011, 0014]
---
# ADR 0015: The image check with a stamp: the image is checked before and after its clone, and hashed again only when it changed

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0011](0011-the-image-of-a-run.md) checks the digest of the image's clone at every run, and says a stored result is considered when a measured image costs more than 100 ms to check. The `rust` image of [ADR 0014](0014-image-variants-and-a-rust-toolchain.md) (625 MB, 2,869 entries) costs 150 ms to hash.

A clone has new inodes and new change times, so nothing stored about the image's folder can vouch for a clone. The folder itself can be vouched for: a change to any of its files moves that file's change time, which a program cannot set.

## Decision

- **The image's folder is checked, before and after its clone is made.** `Sandbox::run` asks `Images` for the digest of the request's image folder, refuses it with `image_mismatch` when it is not the request's, clones it, and asks again. A change between the two checks is seen by the second, so the clone holds what was checked. This replaces checking the clone (ADR 0011).
- **A new adapter, `StampedImages`,** answers the digest from a stamp while the folder has not changed:
  - **The fingerprint** of a folder is the SHA-256 of each entry's relative path, mode, size, modification and change times, inode and device, in path order, with the folder's own. It reads metadata only.
  - **The stamp** is a file beside the folder (`rootfs.checked`), outside the tree its digest counts. It holds the fingerprint and the digest.
  - **A check** computes the fingerprint. When the stamp has it, the stamp's digest is the answer. Otherwise the folder is hashed, its fingerprint is taken again, and the stamp is written, in one move, only when the two fingerprints are equal.
  - A stamp that cannot be read or written is not an error: the folder is hashed.
- **`TreeImages` stays,** hashing at every call, for a caller that wants no stamp. The command uses `StampedImages`.
- **The stamp is trusted as the folder is.** Whoever can write the stamp can write the image beside it, and the image's owner is the only one who can.

### Measured

ledgerbook, workspace `ampoule`, measurement `sandbox-image-check`, `ampoule sandbox run -- true` with the `rust` image, 20 runs each: 526 ms median (498–542) when the clone is hashed in full, 368 ms (345–398) with the stamp.

### Criteria

- A stamp for the folder as it is is believed without hashing; a changed file whose size and times are put back, a changed mode and a new file are each hashed again; a copy of the folder has another fingerprint; a broken stamp is ignored and replaced; an unreadable folder is `sandbox_unavailable`.
- A run whose image changes between the two checks is refused with `image_mismatch`, boots nothing, and leaves nothing behind.
- With `StampedImages`, a changed image is seen at the next run.

## Consequences

**Positive**
- A run with a large image no longer hashes it: the check of the `rust` image costs a walk of its metadata.
- The first check after a build hashes the image, so a change made outside ampoule is still seen.

**Negative**
- The image's folder is checked, not the clone, so the guarantee that the clone is the checked image rests on the two checks and on change times, not on hashing what boots.
- A file beside each image, which `image/build` does not write and a run does.

## Alternatives considered

- **Check the clone, as before.** Exact, but it costs the whole hash at every run. Rejected for images past 100 ms.
- **Check only after a build, or when asked.** Cheaper still, but a change to the image after the build would boot unseen. Rejected.
- **A fingerprint without change times** (sizes and modification times only). A program can put a modification time back. Rejected.

## Open questions

- None.

# ampoule-image

The adapters of the core's `Images` port ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): the digest of a guest image folder, which is carboy's, and the fetch of the guest image this build pins. A run asks for the digest before and after it clones the image, and boots nothing when it is not the digest its request names. The [image build](../../image/README.md) runs the same code, so the digest it pins is the one a run checks.

Depends on [`ampoule-sandbox`](../ampoule-sandbox/README.md), carboy and carboy's walk (another product) for the digest, `sha2` for the stamp and the archive's check, and `flate2`, `tar` and `tempfile` for the fetch. It must not depend on any other adapter: a download goes through its `Download` port, which [`ampoule-download`](../ampoule-download/README.md) implements.

## Interface

| Item | Is |
|---|---|
| `tree_digest(folder)` | The digest of a folder, carboy's root digest, as 64 lowercase hex digits |
| `TreeImages` | `Images` on this machine: `digest` is `tree_digest`, and a folder that cannot be read is `sandbox_unavailable` |
| `StampedImages` | `Images` with a stamp: the digest from the stamp beside the folder (`rootfs.checked`) while the folder's `fingerprint` is the stamp's, and a full hash, then a new stamp, when it is not. The command uses it |
| `fingerprint(folder)` | The SHA-256 of every entry's path, mode, size, times (change time too), inode and device. Metadata only |
| `fetch_image(archive, digest, dest, download, progress)` | The guest image fetched: the `Archive` (its URL and SHA-256) downloaded through `Download` and checked, unpacked as a root beside `dest`, its tree checked against `digest`, and moved into place in one rename. Nothing is kept from a failure |
| `Download`, `Archive` | The port that fetches a URL into a file, and what is fetched |
| `FetchError` | `image_fetch_failed`, `image_mismatch`, `image_invalid`, `image_store_failed`, from `code()`; `CODES` lists them |
| `ampoule-image-digest DIR` | A binary that prints the digest, for `image/build` and `image/digest` |

```rust
let digest = ampoule_image::tree_digest(std::path::Path::new("rootfs"))?;
```

## The digest

carboy's root digest of the folder, worked out without writing an image (carboy's core README has the format): each file's SHA-256, each link's target, and for each folder the kind, mode, name and digest of every entry, up to the root.

- Owners and times are not counted. A link's mode is not counted, and neither is the folder's own.
- A pipe or a socket is counted as a node of its kind; a device is refused, and so is a path that is not a folder (a link to a folder too).
- carboy reads the files on one thread per processor; the digest does not depend on how they are shared.
- The stamp (`rootfs.checked`, format `ampoule-image-stamp-2`) holds the digest and the folder's fingerprint, read by one thread: a guest image is a few hundred entries. A stamp of format 1 held the digest before carboy's and is not believed.
- Unix only: on Windows, which has no VM sandbox, every digest is refused.
- `examples/digest.rs` measures the full digest and the stamped check of an image copy, with its ledgerbook spec beside it.

## The fetch

The archive is a gzip tar of a whole root and is untrusted: an entry may only be a file, a folder or a link under plain names, and nothing is written through a link; a link may be absolute, as a root's are, since it is resolved in the guest. A hard link becomes a copy, a path in the archive twice is refused, and modes are kept without set-id bits; a folder keeps its sticky bit, as `/tmp` has it, since the digest counts it.

A test pins the digest of a small fixed tree, and another checks it against the root digest of the image carboy writes of a tree, so the format cannot change unseen.

## Test

```sh
cargo test -p ampoule-image
```

# ampoule-image

The adapters of the core's `Images` port ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): the digest of a guest image folder, and the fetch of the guest image this build pins. A run asks for the digest before and after it clones the image, and boots nothing when it is not the digest its request names. The [image build](../../image/README.md) runs the same code, so the digest it pins is the one a run checks.

Depends on [`ampoule-sandbox`](../ampoule-sandbox/README.md), `sha2`, and `flate2`, `tar` and `tempfile` for the fetch. It must not depend on any other adapter: a download goes through its `Download` port, which [`ampoule-download`](../ampoule-download/README.md) implements.

## Interface

| Item | Is |
|---|---|
| `tree_digest(folder)` | The digest of a folder, as 64 lowercase hex digits |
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

Version 1 of ampoule's tree digest: the SHA-256 of the line `ampoule-tree-digest-1`, then one record for each entry under the folder, in the byte order of its relative path (`/` between names).

| Entry | Record |
|---|---|
| Folder | `d`, the path, a zero byte, the mode (4 bytes, big-endian) |
| File | `f`, the path, a zero byte, the mode, the size (8 bytes, big-endian), the file's SHA-256 |
| Link | `l`, the path, a zero byte, the target, a zero byte |

- The mode is the permission bits (`0o7777`). A link has none: Linux ignores it, and macOS sets it from the umask. Owners and times are not counted.
- A device, a socket or a pipe is refused, and so is a path that is not a folder (a link to a folder too).
- Files are hashed by one thread per processor; the digest does not depend on how they are shared.
- The stamp's fingerprint reads the tree with [`ampoule-walk`](../ampoule-walk/README.md), one thread per processor, so a toolchain pack of tens of thousands of files is checked in milliseconds.
- Unix only: on Windows, which has no sandbox yet, every digest is refused.

## The fetch

The archive is a gzip tar of a whole root and is untrusted: an entry may only be a file, a folder or a link under plain names, and nothing is written through a link; a link may be absolute, as a root's are, since it is resolved in the guest. A hard link becomes a copy, a path in the archive twice is refused, and modes are kept without set-id bits.

A test pins the digest of a small fixed tree, checked against a separate implementation of this table, so the format cannot change unseen.

## Test

```sh
cargo test -p ampoule-image
```

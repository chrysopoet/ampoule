# ampoule-erofs

The disk image adapter ([ADR 0037](../../docs/adr/0037-toolchain-packs-as-read-only-disks.md)): `ErofsWriter` implements the `DiskWriter` port of [`ampoule-sandbox`](../ampoule-sandbox/README.md) and writes a folder as one uncompressed, read-only erofs image, the same bytes for the same folder. A guest mounts the image as a disk.

It depends on `ampoule-sandbox` and on the library of `rust-fs-erofs`, pinned to one version, and on no other ampoule crate. Nothing that does not write an image depends on it, so the library's twenty or so crates (among them decompressors that an uncompressed writer does not use, and that its features cannot switch off) are here and nowhere else.

## What it holds

| Entry of the folder | In the image |
|---|---|
| File | Kept, with its permission bits; its bytes are read once, when the writer reaches it |
| Folder | Kept, with its permission bits |
| Symlink | Kept, with its target as written |
| Hard-linked file | A file under each of its names |
| Socket, device, pipe | Left out, and counted in `DiskImage::skipped` |
| A name that is not UTF-8 | Refused: `Error::GrantEntryUnsupported`, naming the entry |

Every entry is owned by root and has no time, so the same folder gives the same bytes. The block size is 4096. The image is written beside its final name and renamed into place, so a failure (`Error::GrantImageFailed`) leaves nothing at the image's path. `DiskImage::digest` is the SHA-256 of the file. The image is readable by its owner only (mode 0600), since it holds a copy of a granted folder. `measure` counts the regular files of a folder and their sizes, which the core's rule for a read-only grant needs ([ADR 0038](../../docs/adr/0038-read-only-grants-as-disks.md)).

## Example

```rust
use ampoule_erofs::ErofsWriter;
use ampoule_sandbox::DiskWriter;

let never = std::sync::atomic::AtomicBool::new(false);
let image = ErofsWriter.write(std::path::Path::new("/pack"), std::path::Path::new("/store/pack.img"), &never)?;
println!("{} bytes, sha256 {}", image.bytes, image.digest);
# Ok::<(), ampoule_sandbox::Error>(())
```

## Tests

The contract of the port from [`ampoule-testkit`](../ampoule-testkit/README.md), which every writer passes, and cases of its own that read the image back with the library's reader: contents, modes, a symlink, ownership, a hard link. A name that is not UTF-8 cannot be made on APFS, so that case is checked on Linux only. An ignored test checks an image with `fsck.erofs` in a container, and needs Docker. A set interruption flag stops a write between entries and between the library's writes, and removes the partial image ([ADR 0056](../../docs/adr/0056-a-world-without-a-copy.md)); the contract checks a flag that is set before the write.

## Decisions

[ADR 0037](../../docs/adr/0037-toolchain-packs-as-read-only-disks.md) chose the format and this writer; [ADR 0038](../../docs/adr/0038-read-only-grants-as-disks.md) uses it for read-only grants.

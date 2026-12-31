# poet-sandbox-image

The disk adapter ([ADR m8p3](../../docs/adr/belljar-runner-and-packs.md)): `CarboyWriter` implements the `DiskWriter` port of [`poet-sandbox`](../poet-sandbox/README.md). It writes a folder as a snapshot image and the image's EROFS sidecar, the same bytes for the same folder. The guest attaches both as block devices and mounts the sidecar read-only, with the image as its extra device.

It depends on `poet-sandbox` and on `poet-vm`'s image crates: `poet-vm-layer` walks the folder and writes the image, `poet-vm-image` defines the image format, and `poet-vm-erofs` writes the sidecar from it. It depends on no other `poet-sandbox` crate.

## What it holds

| Entry of the folder | On the disk |
|---|---|
| File | Kept, with its permission bits |
| Folder | Kept, with its permission bits |
| Symlink | Kept, with its target as written |
| Hard-linked file | A file under each of its names |
| Pipe, socket | Kept as a node of its kind, with its permission bits, and written into the sidecar as the kernel's FIFO or socket inode |
| Device | Left out, and counted in `DiskImage::skipped` |
| A name or a symlink's target that is not UTF-8 | Refused: `Error::GrantEntryUnsupported`, naming the entry. Windows cannot name it, so the rule is the same on every system |

No entry has an owner, a time or a host inode, so the same contents give the same bytes. The sidecar is beside the image at `sidecar_path(image)` (the image's name with `.sidecar` added). It is a function of the image: `DiskImage::digest` (the image's SHA-256) names the disk, and `DiskImage::sidecar_digest` lets a kept disk's sidecar be checked. Both files are written in a folder of their own beside the image, readable by its owner only (mode 0600, since they hold a copy of a granted folder), and renamed into place. A failure (`Error::GrantImageFailed`) or a set interruption flag (`Error::Interrupted`) leaves nothing at either path. `measure` counts the regular files of a folder and their sizes, which the core's rule for a read-only grant needs. `sha256_of` gives a file's SHA-256 and length: the name a disk's image and a seed's image are kept and checked by.

Its `producer` names `LAYOUT`, the version of what it writes, and the image format (`poet_vm_image::VERSION`); a kept pack is kept with it, and written again when it changes. A test pins the producer to the digests of a fixed folder: when the bytes change, it fails until `LAYOUT` is raised and the new digests are pinned with it.

## Example

```rust
use poet_sandbox::DiskWriter;
use poet_sandbox_image::CarboyWriter;

let never = std::sync::atomic::AtomicBool::new(false);
let disk = CarboyWriter.write(std::path::Path::new("/pack"), std::path::Path::new("/store/pack.img"), &never)?;
println!("{} bytes, sha256 {}; sidecar {} bytes", disk.bytes, disk.digest, disk.sidecar_bytes);
# Ok::<(), poet_sandbox::Error>(())
```

## Tests

`tests/carboy.rs`: the contract of the port from [`poet-sandbox-testkit`](../poet-sandbox-testkit/README.md), which every writer passes, and cases of its own that read the image back with `poet-vm-image`'s reader (contents, modes, a symlink, no time, a hard link) and check that the sidecar is the one `poet-vm-erofs` makes from the image. A name that is not UTF-8 cannot be made on APFS, so that case is checked on Linux only. A real world seeing a disk at its guest path is tested in [`poet-sandbox-engine`](../poet-sandbox-engine/README.md).

## Measurements

The ledgerbook measurement `ampoule-grant-disks` (a folder written as a disk, booted in a microVM guest and read whole, before the microVM was removed) is the evidence of ADR m8p3; the example that ran it went with the microVM.

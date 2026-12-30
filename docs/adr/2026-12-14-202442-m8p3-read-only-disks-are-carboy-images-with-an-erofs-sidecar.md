+++
id = "chrysopoet/ampoule/m8p3"
area = "design"
needs = ["chrysopoet/ampoule/cz6e", "chrysopoet/ampoule/nbn5"]

[[claim]]
id = "c1"
text = "Every case of the disk contract passes for the carboy writer, and its own cases read the image back with carboy and find the sidecar carboy makes from it"
check = "command cargo test -p ampoule-carboy --test carboy"

[[claim]]
id = "c4"
text = "A kept pack whose sidecar changed fails its check, and one whose sidecar is gone is built again"
check = "test crates/ampoule-packs/tests/packs.rs::a_changed_sidecar_fails_its_check_and_a_missing_one_is_built_again"

[[claim]]
id = "c6"
text = "A guest reads a disk whole at most 10 % slower than the erofs image on the crates, and at most 30 % slower on the 100,000 tiny files"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" compare --measurement ampoule-grant-disks --observation read_ms --a erofs-crates --b disk-crates --require-not-worse disk-crates --tolerance 10 && ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" compare --measurement ampoule-grant-disks --observation read_ms --a erofs-files --b disk-files --require-not-worse disk-files --tolerance 30"

[[claim]]
id = "c7"
text = "The carboy writer writes the crates at least 5 % sooner than the erofs writer"
check = "measurement ampoule-grant-disks write_ms disk-crates erofs-crates"
bound = "{'min_gain_percent': 5}"

[[claim]]
id = "c8"
text = "The carboy writer writes the tiny files at least 50 % sooner than the erofs writer"
check = "measurement ampoule-grant-disks write_ms disk-files erofs-files"
bound = "{'min_gain_percent': 50}"

[[claim]]
id = "c9"
text = "A guest reads the crates from a disk at least 30 % sooner than from a share"
check = "measurement ampoule-grant-disks read_ms disk-crates share-crates"
bound = "{'min_gain_percent': 30}"

[[claim]]
id = "c10"
text = "A guest reads the tiny files from a disk at least 80 % sooner than from a share"
check = "measurement ampoule-grant-disks read_ms disk-files share-files"
bound = "{'min_gain_percent': 80}"

[[claim]]
id = "c11"
text = "No erofs writer of ampoule's own is left: no crate, no manifest naming one, no rust-fs-erofs in the lock"
check = "test crates/ampoule-cli/tests/architecture.rs::no_erofs_writer_is_left"

[[claim]]
id = "c12"
text = "A kept pack that another producer wrote is built again, and is then kept for the writer that built it"
check = "test crates/ampoule-packs/tests/packs.rs::a_kept_pack_another_producer_wrote_is_built_again"

[[claim]]
id = "c13"
text = "The carboy writer's producer is pinned to the digests of the image and sidecar it writes for a fixed folder"
check = "test crates/ampoule-carboy/tests/carboy.rs::the_producer_is_pinned_to_the_bytes_it_writes"
+++
# Read-only disks are carboy images with an EROFS sidecar

## Context

A toolchain pack is kept on the machine as a disk ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), and so, while ampoule had a microVM, was a read-only grant of many small files: a file on the host that the machine attached as a block device and the guest mounted read-only. A disk was one erofs image, written by ampoule's own adapter on the library of `rust-fs-erofs`, about twenty crates, among them decompressors that an uncompressed writer does not use.

carboy, which ampoule already uses for the workspace walk and the image digest, now writes a sidecar of a carboy image: the EROFS metadata a Linux kernel mounts, with the image itself as its extra device, and each file of 16 KiB or more read from the image's own data. On 2026-12-14 the guest kernel of the pinned libkrun (Linux 6.12.115) mounted such a pair with `mount -t erofs -o device=/dev/vdb /dev/vda` and read small files, a large file and a symlink from it.

Measured with ledgerbook in the microVM, before its removal (measurement `ampoule-grant-disks`), on the vendored crates (14,138 files, 314 MB) and on 100,000 files of 64 bytes: carboy writes a disk faster than the erofs writer, most of all for many tiny files, and a guest reads it as fast for the crates and somewhat slower for the tiny files. The figures are in the evidence; the bounds below are what they must meet.

## Current State

1. **A disk is a carboy image and its sidecar.** `ampoule-carboy`'s `CarboyWriter` implements the `DiskWriter` port: it writes the folder as a carboy image (carboy's walk and snapshot) and the image's sidecar (`carboy-erofs`) beside it, at `sidecar_path(image)`, the image's name with `.sidecar` added. A `Disk` names both, and `Disk::of` puts the sidecar where the rule says.
2. **The same contents give the same bytes.** The walk gives every entry no time and no host inode, and carboy keeps no owner, so a disk's SHA-256 names what the folder holds. A name or a symlink's target that is not UTF-8 is refused, as before, since Windows cannot name it.
3. **The image's SHA-256 names the disk.** The sidecar is a function of the image, so the receipt keeps the image's digest. The writer gives the sidecar's digest too, and a kept pack's stamp holds both, one line each: a pack is checked against both before a command uses it, and one whose sidecar is gone or whose stamp has another form is built again.
4. **A kept disk records its producer.** A disk is derived data, so the `DiskWriter` port names what writes it (`producer`), and the stamp keeps that name as its third line. A kept pack whose producer is not the writer's is built again. The carboy writer's producer is its own layout version and carboy's image format version; a test pins it to the digests of a fixed folder, so a change of bytes fails that test until the layout version is raised.
5. **A world reads the carboy image in place.** belljar's runner places a pack's image at its guest path as a shared image and never reads the sidecar ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md), [ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)). The sidecar is written and checked with the pack, so a kept pack serves a machine whose guest has a kernel, should one come back; nothing in ampoule mounts it now.
6. **`ampoule-erofs` is deleted,** and with it `rust-fs-erofs`. No erofs image of ampoule's own is written.
7. **Every read-only grant is a share.** The runner packs a grant's folder into its world's image itself, so a disk written first would only be read again; the rule that chose a disk for a grant of many small files went with the microVM.

## Consequences

- A pack is written much faster than an erofs image of it, most of all for many tiny files (claims c7, c8).
- A disk takes more room on the host than an erofs image: carboy places each file's data on a 16 KiB boundary, and the sidecar copies every file under 16 KiB. A kept pack takes more room for as long as it is kept, the sidecar's share of it for no reader now.
- The command ships carboy's sidecar writer in place of `rust-fs-erofs` and its decompressors.
- A kept pack of the earlier form, or of another producer, is not believed, and is built again on first use (claim c12). A change to carboy that keeps its format version but changes its bytes is caught by the pinned test, not by the format version (claim c13).
- The read figures (claims c6, c9, c10) were measured in the microVM's guest, which mounted the sidecar; they are the evidence of the format, and no reader runs them now. Linux and Windows hosts are not verified.

## Alternatives considered

- **ampoule's erofs writer on `rust-fs-erofs`,** the solution before this one. It wrote one file, which reads slightly faster in a guest for many tiny files. Rejected: it took about three times as long to write such a folder, it was ampoule's own format writer beside the carboy images ampoule already makes, and its library brought about twenty crates.
- **One file holding the image and its metadata,** which carboy's sidecar decision rejected: the image is then not at byte 0 of its file, and nothing is gained for a guest.
- **The carboy image alone, read through a file server or a process in the guest.** A guest kernel cannot mount a carboy image, and a share reads the same trees several times slower than a disk.
- **A disk for a read-only grant of many small files,** chosen by its file count and average size: the solution while the microVM read grants through a file server, which read such a grant several times slower than a disk. Rejected once every world packs its grants into its own image.
- **A kept pack believed on its stamp alone,** the solution before decision 4: a writer or a format that changed would have left packs of its old bytes in use, never rebuilt.
- **The producer's identity read from crate versions,** or from a digest of the writer's binary. Rejected: the crate versions do not change with the code, and a binary digest changes with every build, so packs would be rebuilt for nothing.
- **The microVM's agent mounting each disk's sidecar,** attached as two block devices (`--disk SIDECAR IMAGE GUEST`). Rejected with the microVM ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)).

## Claims

Each claim's check is in the record of this ADR; the figures are in the evidence, the bounds here.

- **c1:** every case of the disk contract passes for the carboy writer, and its own cases read the image back with carboy and find the sidecar carboy makes from it.
- **c4:** a kept pack whose sidecar changed fails its check, and one whose sidecar is gone is built again.
- **c6:** a guest read a disk whole at most 10 % slower than the erofs image on the crates, and at most 30 % slower on the 100,000 tiny files.
- **c7:** the carboy writer writes the crates at least 5 % sooner than the erofs writer.
- **c8:** the carboy writer writes the tiny files at least 50 % sooner than the erofs writer.
- **c9:** a guest reads the crates from a disk at least 30 % sooner than from a share.
- **c10:** a guest reads the tiny files from a disk at least 80 % sooner than from a share.
- **c11:** no erofs writer of ampoule's own is left: no crate, no manifest naming one, no `rust-fs-erofs` in the lock.
- **c12:** a kept pack that another producer wrote is built again, and is then kept for the writer that built it.
- **c13:** the carboy writer's producer is pinned to the digests of the image and sidecar it writes for a fixed folder.

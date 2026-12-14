# ADR m8p3: Read-only disks are carboy images with an EROFS sidecar

## Context

A read-only grant of many small files, and every toolchain pack, reaches the microVM's guest as a disk ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): a file on the host that the machine attaches as a block device and the guest mounts read-only. A disk was one erofs image, written by ampoule's own adapter on the library of `rust-fs-erofs`, about twenty crates, among them decompressors that an uncompressed writer does not use.

carboy, which ampoule already uses for the workspace walk and the image digest, now writes a sidecar of a carboy image: the EROFS metadata a Linux kernel mounts, with the image itself as its extra device, and each file of 16 KiB or more read from the image's own data. On 2026-12-14 the guest kernel of the pinned libkrun (Linux 6.12.115) mounted such a pair with `mount -t erofs -o device=/dev/vdb /dev/vda` and read small files, a large file and a symlink from it.

Measured with ledgerbook (measurement `ampoule-grant-disks`, `crates/ampoule-krun/examples/disks.toml`), on the vendored crates (14,138 files, 314 MB) and on 100,000 files of 64 bytes: carboy writes a disk faster than the erofs writer, most of all for many tiny files, and a guest reads it as fast for the crates and somewhat slower for the tiny files. The figures are in the evidence; the bounds below are what they must meet.

## Decision

1. **A disk is a carboy image and its sidecar.** `ampoule-carboy`'s `CarboyWriter` implements the `DiskWriter` port: it writes the folder as a carboy image (carboy's walk and snapshot) and the image's sidecar (`carboy-erofs`) beside it, at `sidecar_path(image)`, the image's name with `.sidecar` added. A `Disk` names both, and `Disk::of` puts the sidecar where the rule says.
2. **The same contents give the same bytes.** The walk gives every entry no time and no host inode, and carboy keeps no owner, so a disk's SHA-256 names what the folder holds. A name or a symlink's target that is not UTF-8 is refused, as before, since Windows cannot name it.
3. **The image's SHA-256 names the disk.** The sidecar is a function of the image, so the receipt keeps the image's digest. The writer gives the sidecar's digest too, and a kept pack's stamp holds both, one line each: a pack is checked against both before a command uses it, and one whose sidecar is gone or whose stamp has another form is built again.
4. **The machine attaches each disk as two block devices,** its sidecar and then its image, in the order of the world's disks. The runner's line is `--disk SIDECAR IMAGE GUEST`, under protocol 2. The agent mounts the sidecar of the n-th disk (`/dev/vd` and the letters of device 2n, as Linux names them past `vdz`) read-only as erofs, with `device=` and the device after it.
5. **`ampoule-erofs` is deleted,** and with it `rust-fs-erofs`. No tier mounts an erofs image of ampoule's own: the microVM mounts carboy's sidecar, and the belljar tier packs the carboy image's contents into its world's image and never reads the sidecar ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md), [ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)).
6. **The rule that chooses a disk for a read-only grant is unchanged.** A disk still reads far faster than a share on both trees.

## Consequences

- A grant of many tiny files costs a run much less to write. A guest reads such a grant somewhat slower than an erofs image, within the bound of claim c6, and as fast for a tree of mixed sizes. Where the sidecar's layout loses that time is carboy's to find.
- A disk takes more room on the host than an erofs image: carboy places each file's data on a 16 KiB boundary, and the sidecar copies every file under 16 KiB. A kept pack takes more room for as long as it is kept; a grant's disk is removed as its run ends.
- A guest has two block devices for each disk, so the agent names devices past `vdz`.
- The agent is in the guest image, so the image changes with this decision and the lock pins its new digest. A machine without the image builds it with `image/build` until the image's archive is uploaded as the release asset the lock names.
- The command ships carboy's sidecar writer in place of `rust-fs-erofs` and its decompressors.
- A kept pack of the earlier form is not believed, and is built again on first use.
- Verified on macOS with the pinned libkrun's kernel. Linux and Windows hosts are not verified, as for every disk.

## Alternatives considered

- **ampoule's erofs writer on `rust-fs-erofs`,** the solution before this one. It wrote one file, which reads slightly faster in a guest for many tiny files. Rejected: it took about three times as long to write such a folder, it was ampoule's own format writer beside the carboy images ampoule already makes, and its library brought about twenty crates.
- **One file holding the image and its metadata,** which carboy's sidecar decision rejected: the image is then not at byte 0 of its file, and nothing is gained for a guest.
- **The carboy image alone, read through a file server or a process in the guest.** A guest kernel cannot mount a carboy image, and a share reads the same trees several times slower than a disk.
- **A share for every read-only grant.** No disk to write, but the guest reads many small files several times slower. Rejected, as the measurement's share cells show.

## Claims

Each claim's check is in the record of this ADR; the figures are in the evidence, the bounds here.

- **c1:** every case of the disk contract passes for the carboy writer, and its own cases read the image back with carboy and find the sidecar carboy makes from it.
- **c2:** in a real guest, disks written by the carboy writer are mounted read-only at their paths, in the order given, and a write into one fails.
- **c3:** in a real guest, through the whole sandbox, a read-only grant of many small files is a disk read at its path, named in the receipt with its image's digest, and its image and sidecar are gone when the run ends.
- **c4:** a kept pack whose sidecar changed fails its check, and one whose sidecar is gone is built again.
- **c5:** the agent names each disk's sidecar and image in the order attached, and names devices past `vdz` as Linux does.
- **c6:** a guest reads a disk whole at most 10 % slower than the erofs image on the crates, and at most 30 % slower on the 100,000 tiny files.
- **c7:** the carboy writer writes the crates at least 5 % sooner than the erofs writer.
- **c8:** the carboy writer writes the tiny files at least 50 % sooner than the erofs writer.
- **c9:** a guest reads the crates from a disk at least 30 % sooner than from a share.
- **c10:** a guest reads the tiny files from a disk at least 80 % sooner than from a share.
- **c11:** no erofs writer of ampoule's own is left: no crate, no manifest naming one, no `rust-fs-erofs` in the lock.

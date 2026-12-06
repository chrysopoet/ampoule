---
number: 0043
title: "Toolchain packs as read-only disks"
type: piece
status: Approved
date: 2026-12-06
amends: [0030]
needs: [0015, 0030, 0042]
---
# ADR 0043: Toolchain packs as read-only disks

## Context

[ADR 0030](0030-toolchain-packs-as-built.md) mounts a pack in the guest over virtio-fs, and measured the cost at 26 ms for the start of a run. It did not measure a build. [ADR 0042](0042-toolchain-versions-resolved-on-the-users-machine.md) did, and found that mount is where a build loses its time.

Measured (2026-12-06, this Mac, aarch64, recorded with ledgerbook as `sandbox-task-disk`; the task of [ADR 0014](0014-image-variants-and-a-rust-toolchain.md)'s spike 1; five runs each after a warm-up, an 8 GiB guest with 14 processors; spec in `measurements/adr-0042/`):

| Setup | Median | Range | Against the host |
|---|---|---|---|
| Host | 31.1 s | 30.5–35.2 s | |
| Packs mounted over virtio-fs (ADR 0030) | 48.9 s | 48.2–49.8 s | +57% |
| Packs as read-only ext4 disks | 27.3 s | 27.1–28.3 s | −12% |
| Packs copied into the guest's memory first | 33.3 s | 32.6–33.7 s | +7% |

ADR 0014's criterion is a task at most 25% slower than on the host. The mount fails it. The disks meet it with room, and are faster than the host, which builds onto APFS while the guest builds into memory, so the 12% is not a claim about native speed. All 20 runs passed with the changeset exact. The measurement was a spike: a throwaway runner that attached two raw images, and a command that mounted them.

The format, and the cost of a cold read (the same day, same task and guest, recorded as `sandbox-task-erofs` and `sandbox-task-cold`, five runs each after a warm-up, uncompressed erofs images made by `mkfs.erofs` of erofs-utils 1.9.4):

| Setup | Median | Range |
|---|---|---|
| Host | 32.3 s | 30.6–33.2 s |
| ext4 disks | 28.2 s | 27.9–28.5 s |
| erofs disks | 29.0 s | 27.4–29.4 s |

The two formats are within the spread of each other (the difference of medians, 0.9 s, is 3%), and both are faster than the host. For the cold read, each run wrote the images with `F_NOCACHE`, so the host had none of their pages cached, and a warm run then read them once; the guest's run alone was timed (`guest_ms`):

| Setup | Cold | Warm |
|---|---|---|
| erofs | 28.0 s (27.7–28.6) | 28.1 s (27.5–28.6) |
| ext4 | 27.4 s (26.7–27.5) | 27.9 s (27.6–28.5) |

A cold image costs nothing that this measures: erofs is within the spread, and ext4 was 0.5 s faster cold, which is noise or the order of the runs, not a gain. The task touches part of each image, and the host's SSD may keep a cache of its own, so a slower disk could still show a cost. In a separate check, `mkfs.erofs -T0` with a fixed UUID wrote the same bytes twice for the Zig pack.

What others do, from their documentation, read on 2026-12-06 and not run:

- **Firecracker** attaches a drive as a virtio-block device with an `is_read_only` flag, and has no virtio-fs. **microvm.nix** makes the guest's `/nix/store` a read-only erofs or squashfs disk by default, erofs unless the hardened profile is on, and says "erofs is supposed to be faster"; a virtio-fs share of the host's store is the alternative, and firecracker cannot use it. **Kata Containers** passes container image layers to the guest as erofs images over virtio-blk, for the performance and simplicity it expected over virtio-fs; its guide needs erofs-utils 1.8.2 or newer. **Apple's Containerization** formats a container's root as an ext4 block device with a formatter written in Swift, and says its bind mounts, over virtio-fs, stay slower than native. **Docker Desktop** on a Mac: reports from users and from 2026 measurements put bind mounts over virtio-fs at 3 to 10 times slower than the same work on the guest's own file system, where named volumes live.
- So a read-only erofs or ext4 image over virtio-blk is the usual answer where a guest reads a lot of files, and it agrees with the measurement here.
- **Writers.** The C tool `erofs-utils` is the reference. The Rust crates found: `composefs-rs` and `ostrya-composefs` write EROFS images for composefs, which hold metadata and point at files stored elsewhere, so they are not a self-contained image; `rust-fs-erofs` 0.6.0 (MIT, from 2026-11-11, 3,058 downloads, a reader and a writer that it says produces `fsck.erofs`-clean images; eight normal dependencies, among them decompressors that an uncompressed writer does not need); `erofs-rs` 0.3.0, which reads, and whose builder its own repository has and its crates.io page lists as to do; and `erofs-builder` 0.2.1, an async writer with 80 downloads. Only `rust-fs-erofs` was tried; see the trial below.

The trial of `rust-fs-erofs` (2026-12-06, built and run in a container, after the owner's go-ahead; the code of the trial is in `measurements/adr-0042/erofs-walk/`):

- **Its command, `mkfs.erofs`, leaves symlinks out,** by its own help text. The Node pack has two (`npm`, `npx`), so the command alone would break it. Its library has a symlink node and a node that reads a file's bytes when the writer reaches it, so a walk of about 50 lines of ampoule's own, over the pack's tree, writes a complete image. The packs have no hard links and no names that are not UTF-8.
- **The image of the Node pack, written that way,** was the same bytes on two builds, `fsck.erofs` accepted it, and the guest mounted it read-only, with `npm` working through its symlink (`node --version`, `npm --version`, `node -e`). The Zig and Rust packs, written by its command, were also the same bytes on two builds and accepted by `fsck.erofs`; the Zig image is the same size as `mkfs.erofs` writes (362,250,240 bytes), the Rust image 4 KB larger (527,511,552 against 527,507,456).
- **Speed.** Writing the Zig pack (19,525 files) took 1.1 s and the Rust pack 0.6 s. The task with the packs as its images took 28.5 s (28.2–29.1) against 28.4 s (27.9–28.7) for the images of `mkfs.erofs`, and 34.2 s (31.7–35.4) on the host (`sandbox-task-erofsrs`, five runs each after a warm-up, all passed, changeset exact). The two writers are within the spread.
- **Dependencies.** The library brings 21 crates, among them five decompressors (`lz4_flex`, `am-lz4-flex`, `lzma-rs`, `ruzstd`, `flate2`) that an uncompressed writer does not use and that its features cannot switch off. The crate is about 18,900 lines, 5,800 of them the writer (`mkfs.rs`, with 60 tests). It is young: its first release under this name is from 2026-11, with 3,058 downloads.

Facts the design rests on, read on 2026-12-06:

- libkrun has `krun_add_disk(ctx, id, path, read_only)` for a raw image; the other formats can reference other files, which libkrun's header warns against.
- The guest kernel (6.12.115) lists ext4, squashfs and erofs, and the guest's first disks are `vda` and `vdb`, since the root is a virtio-fs folder, not a disk.
- The command runs as root in the guest, which is not a reason to let it mount: the agent mounts, as it does for the grants ([ADR 0029](0029-a-glibc-base-image.md)).

### Compared with the alternatives

**Measured** (2026-12-06, the same Mac; `sandbox-task-compare`, five runs each after a warm-up; the task of ADR 0014's spike 1, with the project cloned for each run and the vendored crates read-only; every container or guest had 8 GiB, and 14 or 15 processors; the tests were the same, 85 passing in Docker against the host's 86). Each runs the task its own way:

| Setup | Toolchain | Median | Range |
|---|---|---|---|
| Docker Desktop, target in a tmpfs | `rust:1.100.1` image, gcc | 18.2 s | 18.2–18.9 s |
| Docker Desktop, target in the container's file system | the same | 19.1 s | 18.6–19.7 s |
| Apple's `container` 1.7.1, target in a tmpfs | the same image | 20.0 s | 19.5–21.3 s |
| ampoule, packs as erofs disks | Rust and Zig packs | 28.2 s | 27.2–32.8 s |
| Nix in a Linux container (under Docker), store on a volume | nixpkgs `rustc` and `cargo` 1.99.1, `gcc` 16.2.0 | 28.2 s | 27.6–53.6 s |
| Host | Homebrew Rust 1.100.0, Xcode's C compiler | 32.2 s | 31.2–32.7 s |
| Nix on the host | nixpkgs `rustc` and `cargo` 1.99.1, Xcode's C compiler | 35.8 s | 32.9–36.5 s |
| Docker Desktop, target in a tmpfs, with the sandbox's C compiler (Zig as `cc`) | `rust:1.100.1` image, Zig | 38.8 s | 38.1–39.6 s |

- **Docker and Apple's `container` are faster than ampoule,** by 10 s and 8 s (ampoule is 55% and 41% slower), and the spreads do not overlap. Apple's `container` started a container in 0.64 s; its first run of the image took 104 s, once, which was not recorded.
- **The last row isolates the reason:** give Docker the sandbox's C compiler and it takes 20.6 s longer than with gcc, and 10.6 s longer than ampoule. So the packs as disks are not what separates ampoule from Docker and Apple's `container`; the C compiler pack of [ADR 0031](0031-the-c-compiler-pack.md) is. Why ampoule with Zig is faster than Docker with Zig was not looked into. The next measurement replaces it.
- **The Zig replacement, measured** (a later sitting of the same day, `sandbox-task-compare`, five runs each after a warm-up, all passed with the changeset exact): ampoule with the Rust pack and gcc 16.2.0 from nixpkgs in place of the Zig pack. The gcc is its Nix closure (27 store paths, 410 MB) written as one erofs disk and mounted at `/nix/store`, where the compiler wrapper's paths point.

| Setup, same sitting | Median | Range |
|---|---|---|
| Host | 31.5 s | 30.8–33.9 s |
| ampoule, Rust and Zig packs | 27.4 s | 27.3–27.7 s |
| **ampoule, Rust pack and gcc** | **20.0 s** | 19.9–20.1 s |
| Docker Desktop, `rust:1.100.1` | 18.5 s | 18.4–18.6 s |

With gcc, ampoule is 27% faster than with Zig, 37% faster than the host, and 1.5 s (8%) slower than Docker, which the spreads show is a real difference. It matches Apple's `container` (20.0 s, an earlier sitting). So the replacement of the C compiler closes most of the gap to Docker that the disks did not.

A third sitting added clang 21.1.8 from nixpkgs (the wrapper's closure, 48 store paths, 2.1 GB, one erofs disk at `/nix/store`), next to Zig, gcc and Docker (`sandbox-task-compare`, five runs each after a warm-up, all passed with the changeset exact):

| Setup, same sitting | Median | Range | Closure of the compiler |
|---|---|---|---|
| ampoule, Rust and Zig packs | 27.9 s | 27.6–28.1 s | 393 MB (the Zig pack) |
| ampoule, Rust pack and gcc 16.2.0 | 20.3 s | 20.1–20.4 s | 410 MB |
| ampoule, Rust pack and clang 21.1.8 | 20.1 s | 20.0–20.1 s | 2,131 MB |
| Docker Desktop, `rust:1.100.1` | 18.6 s | 18.6–18.8 s | |

gcc and clang are the same speed (the spreads touch at 20.1 s), 28% faster than Zig, and 1.5 to 1.7 s slower than Docker. clang's closure is five times gcc's, with no gain, so the compiler family is not what matters. What Zig adds is likely its wrapper, which starts Zig on every call; that was not measured. That gcc and clang tie suggests the 1.5 s to Docker is not the compiler but the guest, which was not isolated.
- **Nix in a container equals ampoule's 28.2 s,** but includes 6.3 s that the same container spends running `true` in the Nix shell (5.6–22.3 s: the start of the container and Nix's evaluation of nixpkgs), so the task itself takes about 22 s. One of its five runs took 53.6 s, which was not looked into. Nix on the host is 3.6 s slower than the host with its own toolchain, which includes that evaluation.
- **Fetching the toolchain** (`toolchain-fetch-nix`, five runs, the store emptied before each, on this Mac, nixpkgs 0239e8531fa8): Nix substitutes `rustc`, `cargo` and `gcc` for aarch64-linux from its cache in a median 27.0 s (15.9–40.7 s), 52 store paths, 2.2 GB unpacked. Nix cannot run these packages on a Mac, but can fetch them. ampoule's Rust and Zig packs are 0.92 GB unpacked, and resolving the Rust pack alone took 7 to 90 s (ADR 0042). They are of the same order in time, and Nix's closure is 2.4 times larger on disk, with a nixpkgs that lagged by one release (1.99.1 against 1.100.1).

**By what others document** (read 2026-12-06, not run, apart from Docker above):

| | Toolchain reaches the guest as | Against this ADR |
|---|---|---|
| microvm.nix | A read-only erofs or squashfs disk, erofs by default | The same mechanism. It has Nix's reproducible closures and package set; ampoule has four tools. |
| Kata Containers | Image layers as erofs over virtio-blk, for speed | The same mechanism, for container images, in Kubernetes. |
| Apple Containerization | The container's root as an ext4 block device | The nearest on macOS; measured above, 8 s faster than ampoule. Its toolchain is whatever the image holds, one image per set of tools. |
| Firecracker | Block drives, read-only flag; no virtio-fs | A VMM; no policy, lock or receipt. |
| Docker Desktop | Image layers in the VM's disk; bind mounts over virtio-fs, reported 3 to 10 times slower than native | Measured above: 10 s faster than ampoule with gcc, 10.6 s slower with Zig. Its toolchain is an image, not a digest in a receipt. |
| Nix | Closures in a store, substituted from a cache; in a VM as a read-only disk (microvm.nix) | Measured above for the fetch and, in a container, for the task: the same time as ampoule, a closure 2.4 times larger, and a toolchain version from nixpkgs. Reproducible by design, which ampoule's lock reproduces only for the tools it knows. |
| mise, asdf | Installed on the host, for the host's system | Cannot fetch a Linux toolchain for a Linux guest from a Mac, and keep no digest of the unpacked tree (ADR 0030's field check). |
| Dev container features | An install script, run when the container is built | Nothing pinned by digest, no read-only mount, no receipt. |

- **What ampoule does that none of these did in what was read:** a Linux toolchain fetched by a Mac host, pinned in a lock by the digest of its tree, mounted read-only on a disk, and named in a signed receipt, with no network and no install during a run.
- **What the disk is not:** new. microvm.nix, Kata and Apple's container use a read-only block device for the same reason, and this ADR agrees with them.
- **Where the others are better:** Docker and Apple's `container` are faster on this task, today, with gcc. Nix reproduces closures and has a package set ampoule has no answer for. OCI images are what everyone already has. Docker, Kata and Apple's container are mature, and ampoule's runner is a spike.
- **What is not claimed:** "best", "fastest" or "first". The measured comparisons say ampoule is slower than Docker and Apple's `container` with its present C compiler, the same as Nix in a container, and faster than the host.
- **Not measured:** Nix as a microVM, which does not run on a Mac, so Nix in a container and the fetch stand for it; Firecracker and Kata, which need a Linux host; and mise, asdf and dev container features, which are not toolchains for a guest.

### What else the same task showed

With the Rust pack and gcc as erofs disks, the task was run with other settings of the guest (`sandbox-task-tune`, 2026-12-06, five runs each after a warm-up unless said; all else as in the first table):

| Vendored crates (314 MB, 14,138 files) | Median | Range |
|---|---|---|
| Read-only over virtio-fs, as a grant | 21.9 s | 20.5–22.0 s |
| As an erofs disk at `/vendor` | 16.0 s | 15.9–16.1 s |

| Guest processors, 8 GiB | Median | Range |
|---|---|---|
| 4 | 22.8 s | 22.7–22.9 s |
| 8 | 18.0 s | 18.0–18.1 s |
| 12 | 16.5 s | 16.5–16.6 s |
| 14 | 15.9 s | 15.7–16.5 s (15 runs) |
| 15 | 15.8 s | 15.7–15.9 s |
| 16 | 15.8 s | 15.7–15.9 s |

| Guest memory, 14 processors | Median | Range | Passed |
|---|---|---|---|
| 1 GiB | | | 0 of 3 (exit code 1; the cause was not looked at) |
| 2 GiB | | | 0 of 3 (the same) |
| 3 GiB | 15.9 s | 15.8–16.0 s | 5 of 5 |
| 4 GiB | 15.8 s | 15.8–15.9 s | 5 of 5 |
| 6 GiB | 16.0 s | 15.7–16.8 s | 5 of 5 |
| 8 GiB | 15.9 s | 15.7–16.5 s | 15 of 15 |

- **The same idea pays for a read-only folder too.** The crates as a disk are 5.9 s (27%) faster than as a grant, and with them as a disk ampoule's guest, at 16.0 s, is faster than Docker with gcc (18.6 s) on this task. Writing the folder as an image took 0.2 s for `mkfs.erofs` (copied into a container's file system first, so without the cost of reading it from the Mac). A read-only grant as a disk is therefore a change that pays even when the image is made for each run, and more when it is kept while the folder does not change. It is a decision of its own, beyond packs (see Open questions).
- **Processors:** the task scales to about 14 and not beyond (15 and 16 are the same as 14, on a host of 15 cores). Eight processors cost 13% and four 44%. The rule of ADR 0014 for the guest, the host's processors less one, is as good as any.
- **Memory:** the task needs between 2 and 3 GiB with its target in a tmpfs, and 3 GiB cost nothing against 8. The need is the task's, so a default cannot be read from this one; it says the 8 GiB used above was more than needed.

## Decision

### A pack is a disk image

- **The store holds an image, not a tree.** When the host fetches a pack (ADR 0030), it checks each download and the assembled tree against the digest the lock names, as now, and then writes the tree as one raw read-only file system image, `<store>/<tree digest>/pack.img`. The tree is not kept. The digest the lock, the catalog and the policy use stays the tree's, which does not change with the image writer.
- **The image is the same bytes every time for the same tree:** entries in path order, fixed times, owner and identifier. A writer that cannot promise that is not used. The stamp beside the image holds the image's SHA-256, written when the tree was checked.
- **Checked at every run by reading the image once,** against the stamp's digest ([ADR 0015](0015-the-image-check-with-a-stamp.md) has the stamp's trust: whoever can write it can write the image beside it). A mismatch is `toolchain_mismatch`, as now. One sequential read replaces the walk of a tree of 17,000 files.
- **The receipt names both digests:** the tree's, which a reviewer pinned, and the image's, which the guest ran.

### How the guest gets it

- **The machine port gains disks:** a request carries read-only disks as path and guest mount point, and the runner attaches each with `krun_add_disk` in order, read-only, raw format only. The runner hands the agent the list, as `AMPOULE_MOUNTS` does for folders, and the agent mounts the disks in that order at `/toolchains/<tool>`, read-only, and puts each `bin` on `PATH` as now.
- **The start checks see a pack disk as a mount:** each must be mounted read-only at its path, or the guest is refused (the check of ADR 0030, for a disk).
- **The policy does not change.** `toolchains = ["go@1.27.4"]` still names the packs; the lock still gives their digests.

### The format

**erofs, uncompressed.** It matches ext4 on the task within the spread, has the same cold-read behaviour, is what microvm.nix defaults to and Kata passes to guests, and is a format made for read-only images, with a simple layout that is written the same way every time. The guest kernel has it (6.12.115).

The format is still a detail of one adapter behind a port that writes an image from a tree, so a format or a writer changes by a new adapter and the contract test, not by editing the store.

- **The first adapter is the library of `rust-fs-erofs`, pinned to one version,** behind that port, in a crate of its own, so its 21 dependencies are in that crate and in nothing that does not write an image. It passed what the trial asked of a writer: a complete image with the symlinks, the same bytes twice, accepted by `fsck.erofs`, mounted by the guest, and the speed of `mkfs.erofs`'s. The walk over a pack's tree is ampoule's own, and is the part the contract tests cover. This is a file format that is hard to write exactly by hand, as the dependency rules allow a dependency for.
- **An own writer is the fallback,** for uncompressed erofs with files, folders and symlinks only, if the crate stops being kept or its dependencies become a burden. The port and the contract test make it one new adapter. How large it would be is not measured; the crate's writer is 5,800 lines for every layout of the format.
- **Not by running `mkfs.erofs` or `mke2fs`:** neither is on a user's machine, and none exists on Windows. `mkfs.erofs` stays the reference: the images of the measurements were made with it, and it is the check that an image of the first adapter is accepted by the Linux driver and by `fsck.erofs`.
- **No compression:** the guest would pay to decompress on every read, which is not measured, and a pack's download is already compressed.

### Criteria

| Criterion | How it is checked |
|---|---|
| The task of ADR 0014's spike 1 with the packs is at most 25% slower than on the host, in one sitting | `sandbox-task` with ledgerbook, as `sandbox-task-disk` |
| A run with two packs costs no more to start than one without (within the spread) | `sandbox-session` with a policy of two packs |
| The same tree gives the same image, byte for byte, on two builds, and `fsck.erofs` accepts it | Unit test; two builds in a test; a check with `fsck.erofs` in a container |
| A changed image is refused with `toolchain_mismatch`, and nothing is run | Consumer test with the fake adapters |
| A pack disk is read-only: a write into it fails in the guest | Real-VM test |
| The disk of a pack is mounted where the policy says; a guest with a pack mounted elsewhere is refused | Real-VM test, start-check test |
| The image costs at most 2× the tree's size, and the build of one takes at most 10 s for the Rust pack | Measured with ledgerbook |
| A writer that is a crate: the dependencies it adds are counted before and after | `cargo tree`, recorded in the change |
| A pack with symlinks (Node) keeps them: `npm` runs through its link in the guest | Real-VM test |

## Consequences

**Positive**
- A build with packs is as fast as the host's, not 57% slower, and the 25% criterion of ADR 0014 is met with room.
- No copy at the start of a run, and no guest memory spent on the toolchain.
- A pack is checked by one read of one file, and the store holds one file per pack.

**Negative**
- A new component writes the image, with its own tests and contract. That is the larger part of the work.
- A pack on the host is no longer a folder to look in. A command to unpack one for inspection is needed, since macOS cannot mount the image.
- The guest kernel parses a file system the host wrote. The image is made by the host from a checked tree and mounted read-only, but it is another parser in the guest's trust.
- The disk of the root of the guest stays virtio-fs, so a task still pays for it where it reads the root.

## Alternatives considered

- **Keep the virtio-fs mount** (ADR 0030). Rejected: +57% on the task, over the criterion.
- **Copy the packs into the guest's memory at the start of each run.** The fallback: +7% over the host in the measurement, but 4.4 s for every run and several GiB of guest memory, which a disk avoids.
- **The disks made by `mke2fs` or `mkfs.erofs` on the host.** Rejected as the shipped way: not on a user's machine, none on Windows. `mkfs.erofs -T0` with a fixed UUID is reproducible, so it is the reference for checking, not the writer.
- **A read-only disk with compression (squashfs, compressed erofs).** Not chosen: decompression in the guest on each read, not measured.
- **qcow2 or another format.** Rejected: libkrun warns that a non-raw image can name other host files, which the guest could reach.
- **Packs in the root image** (ADR 0014's variants). Rejected in ADR 0022.
- **Docker, Apple's `container` or another OCI runtime as the way to run a task.** Measured: 18 s and 20 s against ampoule's 28 s with the same tests. It is not an alternative to this ADR but to the product: it has no policy, lock, receipt or changeset, which is what ampoule is for. It shows what the C compiler costs (above).

## Open questions

- **Read-only grants as disks.** A read-only grant written as an erofs disk was 27% faster for the vendored crates, and its image took 0.2 s to write. The decision is its own ADR: which grants (read-only ones, above a size?), whether the image is made for each run or kept by a fingerprint of the folder as ADR 0015 does for the image, and what a guest sees when the folder changes while it runs (a disk is a snapshot; a virtio-fs folder is not). It belongs with this ADR's writer and port.
- **Guest memory by default.** The task needed 3 GiB and failed with 2; what a run gets by default, and whether the product reads the need from somewhere or leaves it to the policy, is not decided here.
- **Where the C compiler comes from.** gcc gives the guest 20.0 s against 27.4 s with Zig, so ADR 0031's Zig pack should be replaced, by a new ADR that amends it. The measurement used a Nix closure written as a disk, which was a way to get a gcc that brings its own libc and headers (the image has none), and mounted at `/nix/store` because its paths are absolute. The source for the product is open: the Nix closure itself (its cache gives each path a hash, as the lock wants, but ampoule would need to read its archive format), a gcc built or packaged for a fixed prefix, or a clang from the LLVM project with a sysroot. Each has to be checked for who builds it, how it is pinned, and the size; clang with Zig's own libc is what Zig already is. The measurement says what to aim for: the 20 s of gcc or clang, not the 27 s of Zig. gcc's closure is 410 MB against clang's 2.1 GB at the same speed, so gcc is the smaller choice.
- **Nix as a runner of tasks.** The measurement used Nix in a container and its fetch on a Mac. A Linux host, where microvm.nix runs, would show Nix's own microVM; not available here.
- **The crate as the first adapter,** for the owner: 21 dependencies, young, one project. The alternative is writing the writer first. The decision is recommended here and made by whoever approves this ADR.
- **A slower disk.** The cold measurement used this Mac's SSD; a slower host disk could show a cost. Not measured.
- **Linux and Windows hosts.** libkrun has the same call on Linux, which was not tried. Windows has no libkrun path in ampoule. The writer is pure Rust and does not depend on the host system.
- **The root of the guest as a disk.** The task also reads the root over virtio-fs. A disk root could win more, and is a separate decision with its own measurement.

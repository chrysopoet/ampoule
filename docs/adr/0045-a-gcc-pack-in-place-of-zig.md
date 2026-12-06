---
number: 0045
title: "A gcc pack from Wolfi's packages in place of the Zig pack"
type: piece
status: Approved
date: 2026-12-06
amends: [0030, 0031]
needs: [0006, 0029, 0030, 0031, 0043]
---
# ADR 0045: A gcc pack from Wolfi's packages in place of the Zig pack

## Context

[ADR 0031](0031-the-c-compiler-pack.md) gave the guest a C compiler as a pack: Zig's official build, with `cc`, `c++`, `ar` and `ranlib` written as scripts that call `zig`. Rust needs one to link, and `aws-lc-sys`, `cgo` and many crates need one to compile C.

[ADR 0043](0043-toolchain-packs-as-read-only-disks.md) measured it against the task of ADR 0014's spike 1 and found that, with the packs as disks, `zig cc` is what keeps ampoule from the time of Docker and of Apple's `container`.

Measured (2026-12-06, this Mac, recorded with ledgerbook as `sandbox-task-compare`, five runs each after a warm-up, the Rust pack as an erofs disk, all passed with the changeset exact):

| C compiler in the guest | Median | Range | Sitting |
|---|---|---|---|
| Zig 0.17.1 as `cc` (ADR 0031) | 27.4 s | 27.3–27.7 s | 2 |
| Zig 0.17.1 as `cc` | 27.9 s | 27.6–28.1 s | 3 |
| gcc 16.2.0 from a Nix closure | 20.0 s, 20.3 s, 20.1 s | 19.9–20.4 s | 2, 3, 4 |
| clang 21.1.8 from a Nix closure | 20.1 s | 20.0–20.1 s | 3 |
| **gcc 16.2.0 from Wolfi's packages** | **21.4 s** | 20.6–21.9 s | 4 |
| Docker Desktop, gcc of the `rust:1.100.1` image | 18.5 s, 18.6 s, 19.2 s | 18.4–19.5 s | 2, 3, 4 |

gcc cuts the task by 27 to 28% against Zig. The Wolfi gcc is 1.3 s slower than the Nix one, which the wrappers below account for in part (each call starts a shell). Docker with the sandbox's Zig took 38.8 s against 18.2 s with gcc ([ADR 0043](0043-toolchain-packs-as-read-only-disks.md)), so the compiler, not the guest, is the difference.

**Where a gcc can come from** (read or tried 2026-12-06):

- **Wolfi's packages** are the packages of the guest's own image ([ADR 0029](0029-a-glibc-base-image.md)), pinned by URL and SHA-256 in `image/lock` by `image/lock-packages` ([ADR 0006](0006-the-guest-image-is-reproducible.md)). The repository, `packages.wolfi.dev/os`, is signed, and its index for aarch64 lists every version it has built: gcc 14.2.0 to 16.2.0 (17 versions), binutils 2.39 to 2.47, so an old row keeps resolving, as far as the index shows; that the files of old versions are still served was not tried. Installing `gcc`, `binutils`, `glibc-dev` and `linux-headers` with `apk --no-scripts` into an empty folder gave 25 packages and 536 MB, gcc 16.2.0-r5 and glibc 2.44. It was written as one erofs disk and mounted at `/toolchains/gcc`.
- **A Nix closure** (gcc 16.2.0 with glibc 2.44, 27 store paths, 410 MB) worked, and was the measurement before this one. It needs its paths at `/nix/store`, since the wrapper's paths are absolute, and a reader of Nix's archive format in ampoule.
- **Arm's GNU toolchain** has builds that run on aarch64 Linux and target aarch64 Linux, from Arm, with a C library of their own. It was not tried: no download address was confirmed, and its target is named `aarch64-none-linux-gnu`, which Rust's `cc` calls would have to be told about.
- **clang from the LLVM project** has no C library to go with it, so it would need a sysroot from another source. clang from Nix (2.1 GB) was no faster than gcc (410 MB).
- **Keeping Zig,** which brings its own libc and cross-compiles. Rejected by the measurement above.

How the Wolfi pack was used, in the real-VM trial: the compiler is relocated, so it needs two things at its new place. `--sysroot=/toolchains/gcc` finds the C library's headers and files, and `LD_LIBRARY_PATH=/toolchains/gcc/usr/lib` lets `cc1`, `ld` and `ar` find the libraries they are linked against (`libisl`, `libzstd`, and others). Without the second, `cc1` and `ar` failed to start, and the task failed in `aws-lc-sys`. Both go in wrapper scripts `cc`, `c++`, `ar` and `ranlib`, put first on `PATH`, which set the variable for the tool only, so a program the guest builds does not inherit it. With them, a C program, a Rust program and the whole task built and ran.

## Decision

### The gcc pack replaces the Zig pack

- **A pack `gcc`:** Wolfi's `gcc`, `binutils`, `glibc-dev` and `linux-headers`, and what they need, from Wolfi's packages, mounted as a disk at `/toolchains/gcc` ([ADR 0043](0043-toolchain-packs-as-read-only-disks.md)). It is named in the policy as `gcc@16.2.0`, as a pack is.
- **The Zig pack goes:** its catalog rows, its scripts (`zig-cc`, `zig-c++`, `zig-ar`, `zig-ranlib`, `zig`), the `zig` support of the catalog tool, and their tests, in the change that builds this one. The pack is not kept beside the new one (backwards compatibility is not a requirement for now).

### Where its files come from

- **Each package file is a part of the pack, pinned by URL and SHA-256,** as the image's packages are, with a new layout `apk`. The resolver of `image/lock-packages`, which already resolves a package and its dependencies with Wolfi's own `apk`, writes the rows. The catalog tool ([ADR 0042](0042-toolchain-versions-resolved-on-the-users-machine.md)) resolves them on the user's machine the same way, for the tool `gcc`.
- **An `apk` is read as an archive, and nothing in it is run.** Its files are unpacked under the rules of any archive of a pack (no absolute path, no `..`, no link that leaves the pack, no entry that is not a file, a folder or a link). Its install scripts, its `.PKGINFO` and its signature are not used: the SHA-256 of the file is the check, as for the image.
- **The pack's tree is digested and checked** like any pack, and is then written as an image by the writer of ADR 0043.

### How a command uses it

- **Wrapper scripts,** written into the pack as ADR 0031's scripts were, at assembly: `cc` and `c++` call Wolfi's `gcc` and `g++` with `--sysroot` at the pack's root; `ar` and `ranlib` call binutils'; all four set `LD_LIBRARY_PATH` to the pack's `usr/lib` for the call only. The pack's `bin` is put first on `PATH`, as for every pack, so Rust finds `cc` and `ar`, and so does `cc-rs`.
- **The pack carries its own glibc,** because the compiler's programs are run against it. The guest's image carries one too, from the same Wolfi packages. The versions the catalog pins for both must be the same, which a test checks, so what the compiler builds runs on the guest's libc.

### Criteria

| Criterion | How it is checked |
|---|---|
| The task of ADR 0014's spike 1 with the Rust and gcc packs takes at most 22 s, and at most 25% more than Docker with gcc, in one sitting | `sandbox-task-compare` with ledgerbook |
| The task's changeset is exact in every run | The same |
| C builds and runs; Rust with C code (`aws-lc-sys`) links; C++ builds and runs; `cgo` builds. The first and second were tried; the third and fourth were not | Real-VM test with the network (local 1-hour group) |
| The pack's glibc and the image's glibc are the same version | A check of the catalog and the lock |
| An `apk` with `..`, an absolute path or an escaping link is refused | Unit tests, as for any archive |
| A wrapper sets `LD_LIBRARY_PATH` for its tool only: a program built in the guest runs without it | Real-VM test |
| The rows are the same when resolved twice, and the pack's tree digest is the same on two builds | Unit and consumer tests with the fake download; a real test with the network |
| The pack as a disk is at most 600 MB, and its first fetch takes at most 30 s on this Mac | Measured with ledgerbook |

## Consequences

**Positive**
- The task takes 21 s, not 27 s, and ampoule is 1 to 2 s from Docker and the same as Apple's `container`.
- The compiler is from the same distribution and libc as the guest, pinned the way the image is pinned, so the pack adds no new kind of source.
- The Zig code, scripts and tests go.

**Negative**
- A new layout and an unpacker for `apk` files, with tests.
- The wrappers are a thin shell script around each tool, and cost about 1 s on the task against the Nix closure, which needed none.
- Wolfi's gcc is built for a prefix of `/usr`. The relocation (sysroot and a library path) works for what was tried and may fail for what was not (`cgo`, C++, LTO plugins).
- 536 MB, of which the glibc and some libraries repeat the image's. Trimming it is not decided here.
- Zig's cross-compilation to other targets is gone. Nothing in ampoule used it.

## Alternatives considered

- **Keep the Zig pack.** Rejected: 27 s against 21 s on the task, and 38.8 s against 18.2 s in Docker.
- **A Nix closure as the source.** The fastest measured, 20.1 s and 410 MB. Not chosen: it needs `/nix/store` as a path, and an archive reader for Nix's format, where Wolfi's packages are what the image already pins.
- **clang.** Same speed as gcc and five times the size.
- **Arm's GNU toolchain.** Not tried. Official and relocatable, but with a C library that is not the guest's, and a differently named target.
- **A gcc built by ampoule.** A build that has to be kept reproducible and kept up to date, for no gain over Wolfi's.

## Open questions

- **`gcc@16.2.0` and the revision.** Wolfi numbers its builds (`16.2.0-r5`). Whether the policy names the revision, or the catalog picks the newest of a version, is for the owner. ADR 0042's lock pins the files either way.
- **Trimming the pack.** What the guest's image already has (baselayout, glibc, certificates) could be left out, if the compiler can run against the image's libc. Not tried.
- **`cgo`, C++ and LTO.** Not tried; the criteria say so.
- **Files of old versions.** The index lists them; that they are still served was not tried.
- **x86-64.** The packs and the image are aarch64 only so far.

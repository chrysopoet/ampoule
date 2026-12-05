---
number: 0034
title: "The C compiler pack: Zig's official build, with cc, c++, ar and ranlib"
type: piece
status: Approved
date: 2026-12-05
amends: [0014, 0033]
needs: [0014, 0033]
---
# ADR 0034: The C compiler pack: Zig's official build, with cc, c++, ar and ranlib

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 8's first catalog has a C compiler pack, for crates with C code and cgo. It is also what Rust needs to link at all: on a gnu target, rustc links through `cc`, with glibc's start files and `libc_nonshared.a`, which the base image ([ADR 0032](0032-a-glibc-base-image.md)) does not hold. [ADR 0014](0014-image-variants-and-a-rust-toolchain.md)'s criteria, measured on the old `rust` variant, are to be measured again on a pack ([ADR 0024](0024-toolchain-packs.md)).

Two candidates, tried on a real guest on 2026-12-05:

| | Zig 0.17.1 (ziglang.org) | gcc from Wolfi's packages |
|---|---|---|
| What it is | One official archive (`.tar.xz`, 53 MB; 400 MB and 20,792 files unpacked) with its SHA-256 in `index.json`. `zig cc` is clang 22 with glibc's headers and stubs for each target, built to be moved | gcc, binutils, glibc-dev and their libraries, as a dozen packages; gcc finds glibc's headers and start files only under a sysroot, so the pack would hold glibc too, and `cc` would be a wrapper that passes `--sysroot` |
| C | `zig cc h.c` builds and runs | not tried |
| Rust | links a crate whose build script compiles C, once two flags are mapped (`-Wl,--fix-cortex-a53-843419` dropped, `-lgcc_s` as `-lunwind`), as cargo-zigbuild does | not tried |
| cgo | `CC=… go run` of a cgo program builds and runs | not tried |

## Decision

- **The C compiler pack is Zig's official build,** a catalog row like the others ([ADR 0033](0033-toolchain-packs-as-built.md)): `zig@0.17.1`, mounted at `/toolchains/zig`.
- **Its `bin` folder holds small scripts,** written by the store into the pack after its parts are unpacked, and covered by its tree digest: `cc` and `c++` (`zig cc` and `zig c++`, dropping a target name of rustc's form, `--target=aarch64-unknown-linux-gnu`, which `cc-rs` passes and zig refuses, and `-Wl,--fix-cortex-a53-843419`, and taking `-lgcc_s` as `-lunwind`), `ar`, `ranlib` and `zig`. With the pack, `cc` on `PATH` is Zig's, so cargo links with no variable set, and `CC=cc` serves cgo and the `cc` crate. The scripts are in `ampoule-toolchain`; the catalog names them with a `script TOOL VERSION ARCH PATH SCRIPT` line.
- **`.tar.xz` archives** are read too (Zig publishes no `.tar.gz`), with a pure-Rust decoder (`lzma-rs`), so the build needs no C library.
- **`ampoule-toolchain-catalog zig VERSION`** writes the row from Zig's `index.json`, with its script lines.
- **gcc from Wolfi is rejected** for now: a sysroot of glibc, binutils and gcc in one pack, kept in step with the base's glibc, where Zig is one official file that brings its own.
- **ADR 0014's criteria are measured again on the packs:** the task of spike 1 (`cargo test` of a Rust project) against the host, its changeset exact over repeated runs, and the secret scan.

### Criteria

| Criterion | How it is checked |
|---|---|
| C builds and runs; Rust links a crate with C code; cgo builds | A real-VM test with the network (local 1-hour group) |
| ADR 0014: the spike-1 task at most 25% slower than on the host | Measured with ledgerbook |
| ADR 0014: the changeset exact, and no secret value in the guest, over repeated runs | Measured with ledgerbook |

**Measured** (2026-12-05, this Mac, recorded with ledgerbook):

- **The spike-1 task** (`sandbox-task`, `cargo test --workspace` of a 2026 copy of this project, cold, its crates vendored read-only), five runs each: the host 39.6 s median (36.7–42.8), the sandbox with the Rust and Zig packs, 14 vCPU, 49.1 s (48.9–49.8): **23.9% slower**, within ADR 0014's 25%. The changeset was exact in every run. The first run found a defect: `aws-lc-sys` builds assembly through `cc-rs`, which passes `--target=aarch64-unknown-linux-gnu`, and zig refused it; the scripts now drop it, as cargo-zigbuild does.
- **The secret scan** (`sandbox-secret-scan`, ADR 0005's, on the new base): 20 runs, the real value 0 times in the VM's memory and 0 times on disk, the placeholder 10 to 14 times in memory and once on disk as the control. ADR 0014 ran 100 runs of each; these are 5 and 20.
- **C, Rust with C, and cgo** build and run in the real-VM test, with nothing set but the policy's packs.

**Not verified:** x86-64, Linux and Windows hosts; C++ beyond `zig c++ --version`.

## Consequences

**Positive**
- Rust, cgo and C build in the guest from official downloads, with no compiler installed on the host or in the image.

**Negative**
- Zig's linker is not GNU ld: a build that passes another flag it does not take fails until the script maps it.
- The pack is 400 MB unpacked and 20,792 files, most of them libc sources for other targets.

## Alternatives considered

- **gcc from Wolfi's packages.** Rejected above.
- **Setting `CC` and cargo's linker in the policy, with `zig cc` and no scripts.** Rejected: cargo's linker setting takes one program, not `zig cc`, and the flags must be mapped somewhere.
- **`rust-lld` with no C compiler.** Rejected: a gnu target still needs glibc's start files and `libc_nonshared.a`, and crates with C code need a compiler anyway.

## Open questions

- None for this piece.

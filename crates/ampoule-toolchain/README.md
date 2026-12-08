# ampoule-toolchain

Toolchain packs ([ADR 0019](../../docs/adr/0019-toolchain-packs.md), [ADR 0027](../../docs/adr/0027-toolchain-packs-as-built.md)): official toolchains, fetched by the host from a catalog, checked by the digest of each download and of the assembled tree, and mounted read-only in the guest at `/toolchains/<tool>`. It depends on `ampoule-sandbox` and `ampoule-image`, and on no adapter: downloads go through its `Download` port.

## Interface

| Item | Is |
|---|---|
| `Catalog` | The packs that can be fetched: `builtin()` (this build's [`toolchains/catalog`](../../toolchains/catalog)), `parse`, `find(reference, arch)`, `packs` |
| `Pack`, `Part`, `Layout`, `Script` | One tool, version and architecture: its downloads (each with its URL, SHA-256 and layout: `Top`, `Rust`, `Root` or `Apk`), the scripts written after them ([ADR 0039](../../docs/adr/0039-a-gcc-pack-in-place-of-zig.md)), the omitted paths, and the digest of its tree |
| `ToolchainRef`, `REFERENCE_PATTERN` | A pack as a policy names it, `TOOL@VERSION`, and the pattern of one for a schema |
| `Store`, `PackImage` | The packs on this machine, `<store>/<tree digest>/pack.img` with its stamp `pack.img.sha256` ([ADR 0037](../../docs/adr/0037-toolchain-packs-as-read-only-disks.md)): `ensure` fetches, checks and unpacks a pack the first time, writes its tree as a read-only disk image through a `DiskWriter`, stamps the image's SHA-256 and removes the tree; every time after it reads the image once and checks it against the stamp; `with_interrupt` stops a pack's image when the flag is set, and nothing is kept ([ADR 0056](../../docs/adr/0056-a-world-without-a-copy.md)); `assemble` builds one without a known digest, for the catalog's maintainer |
| `resolve`, `read_lock`, `add_to_lock`, `lock_path`, `Catalog::with_lock` | Versions resolved on the user's machine ([ADR 0036](../../docs/adr/0036-toolchain-versions-resolved-on-the-users-machine.md)): `resolve` finds a pack's parts in the vendor's published lists (node, go, rust), downloads and checks them, and returns the pack with the digest of its tree; `add_to_lock` writes its rows to the lock; `read_lock` reads it (no file is an empty lock); `with_lock` adds a lock's packs to the shipped catalog, marked `resolved`, and refuses a row that differs from a shipped one (`toolchain_lock_conflict`) |
| `fetch_into` | The one fetch for a pack and for the guest image ([ADR 0028](../../docs/adr/0028-the-image-fetched-on-first-use.md)): parts downloaded and checked, unpacked beside the destination, the tree checked, one rename; nothing kept from a failure |
| `Download` | The port that fetches a URL into a file; [`ampoule-download`](../ampoule-download/README.md) is the adapter |
| `ToolchainError` | `toolchain_unknown`, `toolchain_fetch_failed`, `toolchain_mismatch`, `toolchain_invalid`, `toolchain_store_failed`, `toolchain_catalog_invalid`, `toolchain_lock_conflict`, from `code()`; `CODES` lists them |

## The catalog

`toolchains/catalog` has `part TOOL VERSION ARCH LAYOUT URL SHA256` lines (one or more for a pack, https only; gzip or xz), `script TOOL VERSION ARCH PATH SCRIPT` lines (a script of this crate written at `PATH` in the pack), and one `tree TOOL VERSION ARCH DIGEST` line for each pack. The resolver behind `ampoule toolchain lock` (ADR 0036) writes a pack's lines from the vendor's checksums.

| Layout | The pack gets |
|---|---|
| `top` | the content of the archive's one top folder (Node, Go) |
| `rust` | the files a Rust component installer's `manifest.in` lists, where its `install.sh` would put them; the script is never run |
| `root` | a whole root, as the guest image's archive: no top folder, and links may be absolute (they are resolved in the guest) |
| `apk` | a Wolfi package ([ADR 0039](../../docs/adr/0039-a-gcc-pack-in-place-of-zig.md)): its gzip members are one tar, written as a root; the entries with a leading dot (signature, `.PKGINFO`, install scripts) are skipped and never run; a hard link becomes a copy; several packages make one tree, and a file in two of them is refused |

## The lock

The lock of a policy file is the same path with the extension `lock` (`lock_path`): `ampoule.toml` has `ampoule.lock` beside it. It holds `part`, `script` and `tree` lines in the catalog's own form, sorted by tool, version and architecture, and is written whole and renamed into place, never by hand. A run reads the policy's exact versions and takes each pack's rows from the shipped catalog or the lock; it resolves and downloads nothing for them. A pack that came from the lock is `resolved` in the receipt: its trust is the vendor's checksum, taken once when it was locked, and the shipped rows were reviewed.

## The scripts

The gcc pack is Wolfi's packages unpacked where they are mounted, so its compiler needs two things at its new place: `--sysroot` at the pack, for the C library's headers and files, and `LD_LIBRARY_PATH` at the pack's `usr/lib`, for the libraries its own programs are linked against. A script sets them for its call only, so what the compiler builds does not inherit them, and keeps the caller's own library path.

| Script | Is |
|---|---|
| `gcc-cc`, `gcc-gcc` | `gcc` as `cc` and `gcc`, with the sysroot and the library path |
| `gcc-c++`, `gcc-g++` | `g++` as `c++` and `g++`, the same |
| `gcc-ar`, `gcc-ranlib` | `ar` and `ranlib` with the library path, and no sysroot |

The catalog may also hold `omit TOOL VERSION ARCH PATH` rows: a path, a file or a folder, that unpacking does not write, a reviewed omission such as the files that a case-insensitive file system cannot hold beside another that differs in case only. The gcc pack omits eight kernel netfilter headers for that, and the `bin` and `sbin` links of `wolfi-baselayout`, whose `lib` and `lib64` links the C library's linker script needs.

## Rules it owns

- **An archive is untrusted:** an entry may only be a file, a folder or a link under plain names; a link may not leave the pack; nothing is written through a link, and a path in the archive twice is refused. Modes are kept without set-id bits.
- **Nothing is kept from a failure:** parts are fetched and unpacked in a folder of their own, and moved into place in one rename only when every download and the tree match the catalog.
- **A pack changed on this machine is refused,** and left where it is to be looked at.

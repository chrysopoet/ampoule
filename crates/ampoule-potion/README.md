# ampoule-potion

Toolchain packs from potion ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): a policy names a pack as `KIND@VERSION`, potion's installer for that kind builds it in an install world the caller gives, the lock beside the policy pins it by potion's digest, and the pack is kept on this machine as a read-only disk image that a guest mounts at `/toolchains/<kind>`. It depends on `ampoule-sandbox` (the `PackMount` of a request and the `DiskWriter` port) and on potion's crates (its core, its installers and its folder store), and on no other ampoule crate: the install world ([`ampoule-install`](../ampoule-install/README.md)) and the disk writer ([`ampoule-carboy`](../ampoule-carboy/README.md)) are given by the caller.

## Interface

| Item | Is |
|---|---|
| `PackRef`, `REFERENCE_PATTERN`, `KINDS`, `kind_of` | A pack as a policy names it: `rust`, `node`, `go` or `python` at an exact version, or `userland` at its dated version (`USERLAND_VERSION`, the day potion pinned its set of packages); the pattern of one for a schema |
| `installer(kind)`, `bins(kind, version, arch)` | potion's installer of a kind, and the folders of its pack that go on `PATH` |
| `Packs` | The packs on this machine, `<root>/<potion digest>/pack.img` with its sidecar `pack.img.sidecar` and its stamp `pack.img.sha256`. `ensure` gives a pack ready to mount: kept and locked, nothing is built; otherwise potion's installer builds it in the world, and an unlocked pack is put in the lock (`with_interrupt` stops the image when the flag is set). `check` reads an image and its sidecar against the stamp, and records their size, inode and change time beside them in `pack.img.checked` once they pass, so it reads them again only once they change (on Unix; another system gives no inode and change time, so every check reads them); `check_in_background` does it on threads while the caller boots a guest |
| `ReadyPack` | A pack ready to mount: its reference, potion's digest, its image and the image's SHA-256, its `bins`; `mount()` is the core's `PackMount` |
| `lock_path`, `read_lock`, `add_to_lock` | The lock of a policy file, the same path with the extension `lock`: potion's own lock format (no file is an empty lock), written whole and renamed into place |
| `bootstrap::write_bootstrap(arch, fetch, image)`, `BootstrapRoot` | potion's bootstrap root, the root of an install world on a machine that keeps no userland pack: the userland's pinned packages, fetched through the caller's `bootstrap::Fetch` and checked against their pins, unpacked as a carboy image, with the image file's SHA-256. Its errors are potion's `BootstrapError`, with their codes |
| `CaseFolder`, `Hdiutil` | A work folder that tells apart names differing only in case (below) |
| `PackError` | `toolchain_unknown`, `toolchain_install_failed`, `toolchain_no_install_world` (missing pack), `toolchain_not_locked` (kept but needs an explicit workspace pin), `toolchain_mismatch`, `toolchain_lock_invalid`, `toolchain_case_unavailable`, `toolchain_store_failed`, `interrupted`, from `code()`. `CODES` lists them |

```rust
let packs = ampoule_potion::Packs::new(toolchains_dir);
let node = ampoule_potion::PackRef::parse("node@26.14.0")?;
let ready = packs.ensure(&node, Some(&lock), Some(&world), &ampoule_carboy::CarboyWriter, &|line| eprintln!("{line}"))?;
```

## How a pack is made

For file policies a matching pin always takes precedence. Without a pin,
Ampoule can reuse one exact local match for the kind, version, architecture
and disk producer. It checks the disk and sidecar before writing the new
pin. Cache probes leave the policy untouched. Two different matching digests
require an explicit pin or an install. A new installation stores its identity
as `pack.lock` beside the disk. Older disks still work with existing pins.
Their stamps alone cannot establish a toolchain version.

1. The installer's plan runs in the install world, which reaches only the installer's hosts. potion's folder store, in a work folder of its own (in the system's temporary folder, or the folder `with_work_folder` names; never in the products' data folder, since the install world makes it a workspace), keeps the result by its digest and writes its tree back, checked against that digest. A locked pack must come out with its locked digest (`toolchain_mismatch`).
2. For the userland, ampoule writes its scripts at `.ampoule/bin` (below).
3. The tree is written as a disk through the `DiskWriter`: `pack.img` and its sidecar `pack.img.sidecar`. The SHA-256 of each, and the writer's `producer`, are stamped beside them, in `pack.img.sha256`, one line each, and the work folder is removed. Nothing is kept from a failure or an interruption. A pack whose sidecar is gone, whose stamp is of another form, or whose stamp names another producer than the writer given, is not kept, and is built again.

| Kind | Its `bins` |
|---|---|
| `rust` | `rustup/toolchains/<version>-<arch>-unknown-linux-gnu/bin` |
| `node` | `bin` |
| `go` | `go/bin` |
| `python` | `python/bin` |
| `userland` | `.ampoule/bin` |

## Case

On macOS volumes that ignore case, each userland or Python build creates its own sparse case-sensitive APFS image under the packs folder. Linux headers and Python terminfo can then hold names differing only in case. Overlapping builds mount independently. Cleanup removes the temporary image after a successful detach. A failed detach leaves the backing file in place. Older shared images are left untouched. A case-sensitive work volume needs no image. Other systems with case-insensitive work volumes report `toolchain_case_unavailable`.

### Inspect an interrupted build

Take the backing image and mount point together from the same entry in
`hdiutil info`. Pass both paths to `ampoule_potion::preview_mount`. Each
build holds an exclusive lock on its own `attachment-v1` file beside the
image. The record names the canonical mount point.

- `Active` means the matching lock is held. Leave the build alone.
- `Unheld` identifies a possible interrupted build or a failed detach.
  Check for other readers and confirm ownership before any cleanup.
- `Unknown` covers older images and mismatched records. Leave them alone.

The preview reports inspection errors to the caller. It never detaches
an image. Neither elapsed time nor a preview establishes that removal is safe.

## The scripts

The userland is Wolfi's packages, so its compiler needs two things at the place it is mounted: `--sysroot` at the pack, for the C library's headers and files, and `LD_LIBRARY_PATH` at the pack's `usr/lib`, for the libraries its own programs are linked against. A script sets them for its call only, so what the compiler builds does not inherit them.

| Script | Is |
|---|---|
| `cc`, `gcc` | `gcc`, with the sysroot and the library path |
| `c++`, `g++` | `g++`, the same |
| `ar`, `ranlib` | with the library path, and no sysroot |

## Tests

```sh
cargo test -p ampoule-potion
```

With potion's fake install world and the real disk writer: a pack built, kept and locked; a kept pack builds nothing; a locked pack that builds with another digest keeps nothing; a failed install keeps its cause; no world is refused; a newer version than the lock names is built and replaces its row; an image changed on this machine fails its check; a pack is installed outside the packs' folder. One ignored test makes the case-sensitive image with the real `hdiutil`.

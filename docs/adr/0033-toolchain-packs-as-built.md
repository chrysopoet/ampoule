---
number: 0033
title: "Toolchain packs as built: a catalog, a checked download, and a pack mounted read-only"
type: piece
status: Approved
date: 2026-12-05
amends: [0019, 0024]
needs: [0011, 0015, 0019, 0024, 0032]
---
# ADR 0033: Toolchain packs as built: a catalog, a checked download, and a pack mounted read-only

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 8 builds [ADR 0024](0024-toolchain-packs.md), with the owner's first catalog: Rust, Node, Go, and a C compiler pack. [ADR 0032](0032-a-glibc-base-image.md) moved the base to glibc, where official Node, Rust (gnu) and Go builds start. ADR 0024 left to this ADR the catalog's form, how it is built, and the libc (now settled). The C compiler pack, which Rust and cgo need to link, is [ADR 0034](0034-the-c-compiler-pack.md), so that each is one change.

The field check that ADR 0024 left open (2026-12-05, from each project's documentation): mise records checksums for other platforms in `mise.lock` (`mise lock --platform`), but installs only for the platform it runs on, and keeps no digest of the unpacked tree; asdf's plugins are scripts, with checksums left to each plugin; dev container features run an install script in the container when it is built. None fetches a Linux toolchain on a Mac host, checked by the digest of its tree, for a guest that runs it read-only and a receipt that names it. That is the gap ADR 0024 named, and it is kept.

Facts read for the design (2026-12-05): Node publishes `node-vX-linux-arm64.tar.gz` and its SHA-256 in `SHASUMS256.txt`; Go publishes `goX.linux-arm64.tar.gz` and its SHA-256 at `go.dev/dl/?mode=json`; Rust publishes each component (`rustc`, `cargo`, `rust-std`) as an installer archive whose `install.sh` copies the files its `manifest.in` lists, with each archive's SHA-256 in `channel-rust-X.toml`.

## Decision

### The catalog

- **`toolchains/catalog`**, in the repository and compiled into `ampoule-toolchain`, as `image/lock` is: lines `part TOOL VERSION ARCH LAYOUT URL SHA256` (one or more for a pack) and `tree TOOL VERSION ARCH DIGEST` (the digest of the assembled pack, computed by `ampoule-image`). A line of another kind, or a pack without its `tree`, is refused when the catalog is read.
- **Two layouts:** `top`, an archive with one top folder, whose content becomes the pack (Node, Go); and `rust`, a Rust component installer, of which the pack gets the files its `manifest.in` lists, where its `install.sh` would put them (Rust). No script of a download is run, on the host or in the guest.
- **The first rows:** Node 26.14.0, Go 1.27.4 and Rust 1.100.1 (`rustc`, `cargo`, `rust-std`), for aarch64. x86-64 rows wait for an x86-64 machine ([ADR 0026](0026-one-list-of-what-comes-next.md)).
- **`ampoule-toolchain-catalog TOOL VERSION`**, a binary of the crate, writes a pack's rows: it reads the vendor's checksums, downloads, assembles and digests the pack, and prints the lines to put in the catalog. It is the kept script ADR 0024 asks for; a new row is one reviewed change.

### A pack

- **Fetched by the host the first time a policy names it,** into `~/.chrysopoet/ampoule/toolchains/<digest>/`: each part is downloaded through the `Download` port, checked against its SHA-256, and unpacked; the assembled tree is checked against the catalog's digest; then it is moved into place in one rename. A part or a tree that fails its check stops the run, and nothing is kept.
- **Unpacking refuses** an absolute path, a `..`, a link whose target leaves the pack, and an entry that is not a file, a folder or a link. Modes are kept; owners and times are not.
- **Checked on every run** by the same stamped digest an image has ([ADR 0015](0015-the-image-check-with-a-stamp.md)), so a pack changed on the host is refused (`toolchain_mismatch`), and an unchanged one costs no hashing. The fingerprint that decides whether to hash again stats every file, so it is read by one thread per processor (the walker of [ADR 0016](0016-a-workspace-read-by-several-threads.md), moved to `ampoule-walk` so the clone adapter and the image's fingerprint share it), and the check runs beside the guest's boot (`Store::check_in_background`) and is waited for before the first command: a failed check drops the sandbox session, which discards it, so no command runs with an unchecked pack.
- **Mounted read-only at `/toolchains/<tool>`,** as a grant of the run, so the start checks see it like any grant; its `bin` folder comes first on `PATH`, which the core sets under the command's own variables.
- **Named in the receipt:** `toolchains`, each with its tool, version and digest. The signed header becomes `ampoule-receipt-4`.

### The policy and the errors

- **`toolchains = ["node@26.14.0", "go@1.27.4"]`** in the policy: exact versions, each `TOOL@VERSION`. `policy suggest` (item 16) will write it.
- **Errors, with their own codes:** `toolchain_unknown` (not in the catalog; exit 2, nothing is downloaded), `toolchain_fetch_failed` (the download failed), `toolchain_mismatch` (a part or a tree is not as the catalog says), `toolchain_invalid` (an archive with an entry a pack may not have), `toolchain_store_failed` (the store's disk), and `toolchain_catalog_invalid` (a catalog line that cannot be read); all but the first exit 1. A pack not in the catalog is found before the workspace is made; packs are fetched after the image and the runner are found, so a request that fails for another reason downloads nothing.

### Where the code lives

- **`ampoule-toolchain`:** the catalog, the references, the layouts, the safe unpacking, the store, and the `Download` port. It depends on `ampoule-sandbox` and `ampoule-image`.
- **`ampoule-download`:** the `Download` adapter over HTTPS (ureq with rustls and the web's root certificates), following redirects. The image download of item 9 uses the same port.
- **`ampoule-testkit`:** a fake download that serves files it is given and fails on demand, and the contract every `Download` passes.

### Criteria

| Criterion | How it is checked |
|---|---|
| A pack is fetched once, checked, and mounted read-only; a second run fetches nothing | A consumer test with the fake download; a real test with the network |
| A changed part, tree or stored pack is refused with its code, and nothing is left | Unit and consumer tests with the fake |
| An archive with `..`, an absolute path or an escaping link is refused | Unit tests |
| Node, Go and Rust from their packs start in a guest: `node --version`, `go run`, `rustc -V` | A real-VM test that needs the network (local 1-hour group) |
| A run with packs costs no more than without them, once fetched (within the spread) | `sandbox-session` with a policy of two packs |

**Measured** (2026-12-05, this Mac, recorded with ledgerbook as `sandbox-session`, ten runs per group, median and range in ms, one `vm run` of `true`):

| Build | No pack | Node (5829 files) | Go (17375 files) | Both |
|---|---|---|---|---|
| First build: the fingerprint read by one thread | 210 (192–226) | | | 343 (327–376) |
| The fingerprint read by several threads | 217 (197–232) | 231 (216–250) | 247 (235–272) | 271 (257–290) |
| The check beside the boot, as built | 221 (212–249) | 229 (209–255) | 234 (218–258) | 247 (231–258) |

As built, two packs add 26 ms, within the noise (`compare`: the spreads overlap). The first build added 132 ms, which the measurement found. The real-VM test fetched the three packs from their vendors (about 330 MB) and ran `node --version`, `go run` and `rustc -V` in a guest; a write into a pack fails.

**Not verified:** x86-64, Linux and Windows hosts. Rust links only with the C compiler pack ([ADR 0034](0034-the-c-compiler-pack.md)).

## Consequences

**Positive**
- A project gets the official toolchain it names, fetched once for every workspace, pinned by digest, and recorded in the receipt.
- No vendor script runs anywhere; a pack is only files.

**Negative**
- The first run with a pack downloads it (Node 35 MB, Go 67 MB, Rust about 230 MB) and needs the host's network.
- The catalog is a list to keep current, by a reviewed change per version.
- A compromised vendor release is a compromised pack: the trust is the vendor's checksum.

## Alternatives considered

- **Running `install.sh` for Rust.** Rejected: a vendor script on the host is code ampoule did not check, and in the guest it would need a writable pack; the `manifest.in` it reads is enough.
- **`.tar.xz` archives.** Rejected for now: every vendor of the first catalog also publishes `.tar.gz`, and gzip needs no further dependency.
- **mise as the downloader.** Rejected in ADR 0024; the field check above confirms it installs only for its own platform.
- **Fetching packs in the guest.** Rejected in ADR 0024: every run would download, and the policy would need the vendor's hosts.

## Open questions

- None for this piece. How far back the catalog goes is a row at a time, as callers need.

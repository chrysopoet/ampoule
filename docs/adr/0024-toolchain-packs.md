---
number: 0024
title: "Toolchain packs: a general image, and language toolchains fetched on the host and mounted read-only"
type: decision
status: Approved
date: 2026-12-05
amends: [0014]
needs: [0005, 0006, 0009, 0011, 0014, 0019]
---
# ADR 0024: Toolchain packs: a general image, and language toolchains fetched on the host and mounted read-only

## Context

[ADR 0014](0014-image-variants-and-a-rust-toolchain.md) gives each language its own image variant: `rust` is 625 MB, and a Go, Node or Python project would each need another variant, with its packages pinned by hand (`image/lock-packages`) and its own ADR criteria. A project also names the version it needs (`go.mod`, `rust-toolchain`, `.nvmrc`), and a variant holds one version of each tool, so a user whose project asks for another has no way to run it.

Limits that decide the design:

- A run boots a clone of the image that is checked against its digest ([ADR 0011](0011-the-image-of-a-run.md)), and the receipt names the inputs of a run ([ADR 0019](0019-signed-receipts.md)). A tool installed inside the guest at run time would be downloaded again in every run, would need its package host in the policy, and would have no digest.
- The guest is a Linux microVM, so a toolchain installed on a Mac host is a program it cannot run. Using it would also give the guest a folder the policy never named ([ADR 0005](0005-the-command-sandbox.md): nothing is granted by default).
- The policy file is the one place a run's inputs are written ([ADR 0009](0009-the-sandbox-command.md)).
- [ADR 0021](0021-what-ampoule-needs-next.md) B (a default policy) and [ADR 0023](0023-less-friction-for-an-agent-loop.md) (less friction for an agent loop) are proposals that this ADR serves and does not depend on.

## Decision

### The image is general, a toolchain is a pack

- **The image stays one general image,** the `base` variant of [ADR 0014](0014-image-variants-and-a-rust-toolchain.md). Language variants are no longer made: the `rust` variant is replaced by a pack, in the change that builds this ADR, and its digest leaves `image/lock`.
- **A pack is a folder:** one tool, one version, one architecture, built for the guest (Linux), never for the host. Its digest is the digest of its tree, computed by `ampoule-image` as for an image.
- **A pack is mounted read-only** in the guest at `/toolchains/<tool>`, by the host-folder mechanism the guest already has (the grants of [ADR 0005](0005-the-command-sandbox.md)), and the agent puts its `bin` folder on `PATH`. Nothing is copied into the clone or installed in the guest, and a run cannot change a pack. A pack is not a grant the user writes: the policy's `toolchains` list is what makes the mount.

### The catalog

- **A catalog lists every pack that can be fetched,** one row each: tool, version, architecture, URL, SHA-256 of the download, and the digest of the unpacked tree. It ships with ampoule, in the repository, like `image/lock`, and a refused row (unknown kind, bad checksum) stops the build.
- **The host fetches a pack the first time a policy needs it,** checks the download against the row's SHA-256, unpacks it into `~/.chrysopoet/ampoule/toolchains/<digest>/` (not per project), and checks the tree against the row's digest. A pack that fails either check is removed and the run does not start. Fetching is done by the host, so the guest's network rules are not involved.
- **The pack folder is not on the user's `PATH`.** The toolchain installed on the host, if any, is never run and never mounted.
- **A script keeps the catalog current.** It reads each vendor's published releases and checksums and writes rows. It is a kept tool with tests; a new row is one reviewed change. Old versions stay.
- **A version not in the catalog is a typed error** (`toolchain_unknown`) that names the tool and the version. Nothing is downloaded outside the catalog.

### Which version

The policy's `toolchains` list is what a run uses, with exact versions: `toolchains = ["go@1.23.4"]`. A run reads nothing else, so it never changes because a project file did. `ampoule policy suggest` ([ADR 0023](0023-less-friction-for-an-agent-loop.md) N2) writes the list, from these sources, highest first:

1. **`mise.toml` or `.tool-versions`,** which many projects already have. They are read as files; mise itself is not run.
2. **The language's own file:** `go.mod` (`toolchain`, then `go`), `rust-toolchain.toml` or `rust-toolchain`, then `rust-version` in `Cargo.toml`; `.nvmrc` or `.node-version`, then `engines.node`; `.python-version`, then `requires-python`.
3. **A user-wide default** in `~/.chrysopoet/ampoule/config.toml` (the order is flag, environment, config file, default).
4. **The catalog's newest stable version,** said to be a proposal, because the project named none.

A minimum or a range becomes the newest catalog version that satisfies it, and the policy holds that exact version. A version in the policy that the project's files disagree with is run as the policy says, with a warning on standard error. The receipt names each pack's digest.

### Where the code lives

- **Not a product of its own, for now.** The logic is a crate of ampoule, `ampoule-toolchain`, with a port for fetching and a contract test, so the core does not know how a pack is downloaded. Another product would use it as a library.
- **Two parts, kept apart inside it:** the catalog and the fetching of packs, and the readers of project files (`go.mod`, `mise.toml` and the others) that `policy suggest` uses. The readers are the part another product would most likely want alone.
- **Why not a product.** A product needs value outside its first user and a narrow interface (the product principles); ampoule is the only user, and a toolchain manager stands near mise, which leads that field, so a product would need a gap to name. The gap here, packs for the Linux guest checked by tree digest and named in a receipt, is a feature of the sandbox. Ampoule's own supervisor was kept in its core for the same reason.
- **When to split.** A second product that needs it is the trigger: an engine manager that fetches pinned llama.cpp and MLX builds does the same work, and a benchmark runner needs the right toolchain for each task. Splitting is then its own decision, with a field check and an ADR.

### Not decided here

Which tools and versions the first catalog holds, how the catalog is built, and the libc of the base and of the packs (see Open questions) are decided in the ADR that builds this one.

## Consequences

**Positive**
- A new language is a catalog row, not an image variant and an ADR. A project gets the version it names.
- The image stays small, so its clone and check stay cheap ([ADR 0015](0015-the-image-check-with-a-stamp.md)). A pack is shared by every workspace and is cloned by none.
- A run's toolchain is pinned by digest and recorded in the receipt, and no network is needed in the guest to get it.
- A project that already has `mise.toml` or `.tool-versions` needs nothing new.

**Negative**
- The first run with a version downloads it: about 150 MB for Go, more for Rust. A user with a toolchain on the host downloads a second one.
- The first run needs the network on the host, and the catalog's rows are a list to keep current.
- A pack is software run in the guest that ampoule did not build. Its trust is the vendor's checksum, so a compromised release is a compromised pack.
- The `rust` variant and its measured criteria of ADR 0014 are replaced, so they must be measured again on a pack.

## Alternatives considered

- **One image variant for each language** (the present design). Rejected: one version per variant, and a variant and an ADR for each language.
- **Installing the toolchain in the guest at run time,** with the package manager. Rejected: downloaded again in every run, needs the host in the policy, and has no digest for the receipt.
- **The toolchain installed on the host.** Rejected: a Mac's build cannot run in a Linux guest, its version is not pinned, and mounting it grants a folder the policy did not name.
- **mise as the downloader.** Rejected by the owner: one more program for a user to install, and the catalog's checksums and tree digests are what the receipt names. Its files are read as a source of versions.
- **A separate file for versions.** Rejected: the policy is the one place a run's inputs are written, and `mise.toml` is already the place many projects write versions.

## Open questions

- **The libc.** The base is Alpine (musl). Go's toolchain is mostly static, so it should run there. Official Rust and Node builds are, as far as I know, linked against glibc and may not run on musl. This is measured first, and decides whether the base changes or a compatibility layer is added.
- **Field check.** Not done. The alternatives to read are mise, asdf and the dev container "features", for how they pin and fetch tools, and whether mise can fetch for another operating system. The formats of the files in the list above are from memory and are checked against real projects when the parsers are built.
- **How far back the catalog goes.** The proposal is the last few minor versions of each tool, and more on request.
- **A native dependency's compiler.** A small shared pack with a C compiler (`build-base`) is the proposal for cgo and crates with C code.
- **The tools of the first catalog,** the owner's choice.

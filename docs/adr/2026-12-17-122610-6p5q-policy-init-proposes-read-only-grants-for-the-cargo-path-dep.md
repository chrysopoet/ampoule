# ADR chrysopoet/ampoule/6p5q: policy init proposes read-only grants for the Cargo path dependencies a project needs

## Context

The guest sees the project at `/work` and nothing else. A Rust project whose `Cargo.toml` names `path = "../vendor/x"` cannot build in it: the folder is outside the project, so no command finds it. The user learns this from a failed build, then writes a `[[grants]]` block by hand with the host folder and the guest place that `..` resolves to. `policy init` already proposes the registry hosts of the toolchains it detects ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md) covers what the guest is shown), but it proposes no folder.

## Decision

- **`policy init` proposes a read-only grant for each folder outside the project that its Cargo path dependencies need.** The proposal is written commented out, as the hosts are, and named on standard error. A grant is packed whole into the guest's world, so none is allowed until the user removes its `#`. Deny by default.
- **The folders are found by reading `Cargo.toml` as text.** A manifest is read and parsed, never run, so no build script or `cargo metadata` runs on the host. The walk starts at the project, follows `workspace.members` (including `dir/*`) and the path dependencies it meets, in `dependencies`, `dev-dependencies`, `build-dependencies`, target sections, `workspace.dependencies` and `patch`. It reads at most 256 manifests of at most 1 MiB each.
- **The grant is the dependency's workspace root.** A dependency in a workspace inherits from the root's manifest, so the root is granted, not the member. A dependency inside the project needs no grant.
- **The guest place keeps the layout.** The guest resolves `..` from `/work` up to `/` and no further, so `../vendor` is at `/vendor`. The policy crate computes the place, not the command.
- **A folder that cannot be placed is left out and named.** That is a system folder (`/etc`, `/usr` and the like), `/work`, `/.ampoule`, a name a grant cannot have, a host path that cannot be written safely in a comment, a place taken by another folder, or more than 32 folders. It shows in `grants_left_out` and on standard error, so the user decides; nothing is guessed.
- **The core decides, the command prints.** The walk is `ampoule-policy`'s `cargo_grants`, used by `propose`. The `policy init` command adds the hint to remove the `#`. With `--json` the output gains `grants` (host, guest, dependency) and `grants_left_out`, described by `schema`.

## Consequences

**Positive**

- A workspace with sibling path dependencies gets the grants it needs as a reviewable proposal, not a failed build.
- Nothing is allowed by it: the proposal is comments, and only the user's edit grants.

**Negative**

- Only Cargo is read. Other toolchains' local dependencies (`file:` in npm, `replace` in Go) are not proposed.
- A dependency that Cargo reaches by a path the manifests do not state (an environment variable, a `.cargo/config.toml` patch) is not found.
- Linux and Windows are not verified; the walk reads files and runs on every system, and the tests that use a newline in a folder name run on unix only.

## Alternatives considered

- **Run `cargo metadata`.** It is exact, but it runs cargo on the host, which resolves and may fetch, and needs the toolchain outside the sandbox. Rejected.
- **Grant the folders without asking.** A grant gives the guest a copy of a whole folder, which may hold secrets. Rejected: deny by default.
- **Grant the dependency's own folder.** A member's manifest inherits from its workspace root, so the build would still fail. Rejected.

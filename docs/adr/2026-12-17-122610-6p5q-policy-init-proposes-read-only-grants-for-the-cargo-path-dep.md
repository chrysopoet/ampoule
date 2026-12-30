+++
id = "chrysopoet/ampoule/6p5q"
area = "design"
needs = ["chrysopoet/ampoule/47ha"]

[[claim]]
id = "c1"
text = "A sibling path dependency is proposed at the guest place where the guest resolves it"
check = "test crates/ampoule-policy/src/cargo_paths.rs::a_sibling_path_dependency_is_granted_where_the_guest_resolves_it"

[[claim]]
id = "c2"
text = "A dependency is proposed as its workspace root, and the paths of that workspace are followed"
check = "test crates/ampoule-policy/src/cargo_paths.rs::a_dependency_is_granted_as_its_workspace_root_and_its_own_paths_are_followed"

[[claim]]
id = "c3"
text = "A dependency inside the project needs no grant, and its own paths are followed"
check = "test crates/ampoule-policy/src/cargo_paths.rs::a_dependency_inside_the_project_needs_no_grant_but_its_own_paths_are_followed"

[[claim]]
id = "c4"
text = "A folder whose place is a system folder, the workspace or the reserved folder is left out and named"
check = "test crates/ampoule-policy/src/cargo_paths.rs::a_dependency_that_would_cover_a_system_folder_or_the_workspace_is_left_out"

[[claim]]
id = "c5"
text = "A path a policy cannot hold is left out, and of two clashing places one is kept"
check = "test crates/ampoule-policy/src/cargo_paths.rs::a_path_a_policy_cannot_hold_is_left_out_and_two_clashing_places_keep_one"

[[claim]]
id = "c6"
text = "A member glob is followed, a missing or broken manifest proposes nothing, and a loop is read once"
check = "command cargo test --offline -p ampoule-policy --lib cargo_paths::tests"

[[claim]]
id = "c7"
text = "A proposed grant is written commented out and read-only, and granting it is valid"
check = "test crates/ampoule-policy/tests/policy.rs::a_path_dependency_is_proposed_as_a_read_only_grant_but_not_granted"

[[claim]]
id = "c8"
text = "A folder name that cannot be written safely is left out, and a dependency name with a line break stays in its comment"
check = "command cargo test --offline -p ampoule-policy --test policy a_dependency"

[[claim]]
id = "c9"
text = "The schema of policy init lists grants and grants_left_out"
check = "test crates/ampoule-cli/tests/cli.rs::the_schema_lists_every_error_code_and_matches_its_snapshot"

[[claim]]
id = "c10"
text = "A backslash in a host path, which every Windows path has, is written escaped and reads back the same folder"
check = "test crates/ampoule-policy/tests/policy.rs::a_backslash_in_a_host_path_is_written_escaped_and_reads_back"
+++
# policy init proposes read-only grants for the Cargo path dependencies a project needs

## Context

The guest sees the project at `/work` and nothing else. A Rust project whose `Cargo.toml` names `path = "../vendor/x"` cannot build in it: the folder is outside the project, so no command finds it. The user learns this from a failed build, then writes a `[[grants]]` block by hand with the host folder and the guest place that `..` resolves to. `policy init` already proposes the registry hosts of the toolchains it detects ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md) covers what the guest is shown), but it proposes no folder.

## Current State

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

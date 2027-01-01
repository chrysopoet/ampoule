+++
id = "chrysopoet/sandbox/workspace-visibility-and-seeds"
area = "design"
needs = ["chrysopoet/sandbox/belljar-runner-and-packs"]

[[claim]]
id = "c1"
text = "Regenerable caches and tagged cache folders are hidden by default, review patterns expose caches, and skip patterns override review."
check = "test crates/poet-sandbox/src/view.rs::a_review_pattern_does_not_show_a_skipped_path"

[[claim]]
id = "c2"
text = "poet-vm overlay composition hides caches and skipped paths of the lower folder while showing what the guest writes at a hidden path."
check = "test crates/poet-sandbox-engine/src/compose.rs::an_overlay_does_not_show_a_cache_or_a_skipped_path_of_the_lower_folder"

[[claim]]
id = "c3"
text = "Folders exceeding the world image size limit are refused before VM launch with workspace_too_large naming the largest entries, excluding hidden and skipped paths."
check = "test crates/poet-sandbox-engine/tests/too_large.rs::a_folder_past_the_image_names_what_to_skip_and_starts_nothing"

[[claim]]
id = "c4"
text = "policy init parses Cargo.toml manifests without running cargo and proposes commented-out read-only grants for external path dependencies at their workspace roots."
check = "test crates/poet-sandbox-policy/tests/policy.rs::a_path_dependency_is_proposed_as_a_read_only_grant_but_not_granted"

[[claim]]
id = "c5"
text = "A read-only seed image mounts under a hidden cache path copy-on-write, is verified by SHA-256, is refused over shown paths, and is excluded from kept patches and applies."
check = "test crates/poet-sandbox-consumer/tests/seeds.rs::a_seed_at_a_path_the_guest_is_shown_is_refused_and_leaves_no_copy"

[[claim]]
id = "c6"
text = "seed make captures only explicitly requested paths without following symlinks, and seed list/delete report typed refusal codes."
check = "test crates/poet-sandbox-cli/tests/cli.rs::a_seed_is_made_listed_and_deleted_and_each_refusal_has_its_code"
+++

# Workspace Visibility, Size Pre-Flight, Path-Dependency Grants, and Read-Only Build Seeds

## Current State

`poet-sandbox` controls which project files enter a guest world image so builds stay fast, bounded, and isolated across runs:

- **Cache hiding, `skip`, `review`, and `skip_ignored` (`poet-sandbox::view`):**
  - Regenerable build folders (`target/` beside a regular `Cargo.toml`, `__pycache__/`, `.venv/` with regular `pyvenv.cfg`, and any ignored directory containing a valid `CACHEDIR.TAG`; never following symlinks for marker checks) are hidden and opaque to the guest by default, cutting start time on a 500 MiB `target/` from ~994 ms to ~83 ms.
  - `review` patterns expose specific caches or ignored inputs; `skip` patterns hide any path regardless of ignore rules and always win over `review`; opt-in `skip_ignored = true` hides all ignored paths except `review` matches.
  - Hidden paths appear empty to the guest so guest Linux build artifacts stay in the CoW layer and never collide with host macOS artifacts.
- **Pre-flight size check (`workspace_too_large`):**
  - Before starting a runner or signing anything, `poet-sandbox-engine` weighs the visible workspace using the exact `Unseen` visibility rules (ignoring hidden/skipped paths) and stops immediately upon exceeding the 16 GiB image limit (~84 ms median for 50,000 files).
  - Refusal returns exit code 2 with `workspace_too_large`, reporting total visible bytes, the limit, and the three largest top-level entries so callers know what to add to `skip`.
- **Static Cargo path-dependency proposals (`poet-sandbox-policy::cargo_paths`):**
  - `poet-sandbox policy init` statically parses up to 256 `Cargo.toml` manifests (<=1 MiB each, never running `cargo metadata` or build scripts), follows workspace members and transitive path dependencies, and proposes commented-out read-only `[[grants]]` at each external dependency's workspace root (preserving relative guest resolution from `/work` up to `/`).
  - Clashing, unsafe, or system-directory mappings are omitted and reported in `grants_left_out`; nothing is granted until the user uncomments it.
- **Read-only copy-on-write build seeds (`poet-sandbox seed`, `--seed PATH=DIGEST`):**
  - A seed is a SHA-256-addressed `poet-vm-image` archive mounted read-only beneath the overlay upper folder at a hidden project path (never a shown path, which fails with `seed_path_shown`).
  - Guest writes go to the per-run CoW layer and never mutate the seed image, so one compromised run cannot poison a subsequent run's build cache.
  - Seeds are verified against their SHA-256 before launch (`seed_changed`, `seed_not_found`), recorded in the signed receipt, and stripped when keeping a copy (`--keep`) so seed outputs never leak into `diff`/`apply` patches. `seed make --only` captures selected paths without following symlinks; `poet-sandbox` remains build-tool-agnostic about what callers place in seeds.

## Rationale & Trade-offs

- **Marker/tag-based hiding over blanket ignore hiding:** ignoring all `.gitignore` paths by default would break builds relying on ignored config or vendored files; explicit markers (`CACHEDIR.TAG`, `target/`, `.venv/`, `__pycache__/`) plus `skip`/`review` give safe defaults with explicit overrides.
- **Immutable read-only seeds over shared writable build caches:** shared writable caches are marginally faster but allow a guest executing untrusted code to plant poisoned build objects for future runs. Immutable CoW seeds cut warm rebuild overhead (from ~22 s to ~1 s on small Rust workspaces) while preserving strict cross-run isolation.
- **Static TOML manifest walking over `cargo metadata`:** avoids invoking host toolchains or network fetches during `policy init`, at the trade-off of not detecting path overrides injected purely via environment variables or `.cargo/config.toml`.

## Verification

- `c1`–`c2`: `crates/poet-sandbox/src/view.rs` and `crates/poet-sandbox-engine/src/compose.rs` verify cache hiding, `skip`/`review` precedence, and overlay opacity.
- `c3`: `crates/poet-sandbox-engine/tests/too_large.rs` and `crates/poet-sandbox/src/view.rs` verify pre-flight weighing, `workspace_too_large` top-entry reporting, and skipped-path exclusion.
- `c4`: `crates/poet-sandbox-policy/tests/policy.rs` and `crates/poet-sandbox-policy/src/cargo_paths.rs` verify static workspace-root path dependency proposals and safe escaping.
- `c5`–`c6`: `crates/poet-sandbox-consumer/tests/seeds.rs`, `crates/poet-sandbox-engine/src/seed.rs`, `crates/poet-sandbox-clone/src/layer/`, and `crates/poet-sandbox-cli/tests/cli.rs` verify seed mounting, SHA-256 enforcement, receipt recording, and patch exclusion.

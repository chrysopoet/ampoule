+++
id = "chrysopoet/sandbox/zero-config-cli-and-agent-hooks"
area = "interfaces"
needs = ["chrysopoet/sandbox/workspace-visibility-and-seeds", "chrysopoet/sandbox/swarms-forks-and-checkpoints"]

[[claim]]
id = "c1"
text = "poet-sandbox-policy merges inline host rules and host-bound secret bindings through poet-proxy validation, rejecting wildcards on secrets and never accepting secret values in policy inputs."
check = "test crates/poet-sandbox-policy/tests/policy.rs::inline_grants_merge_and_enforce_poet_proxy_rules"

[[claim]]
id = "c2"
text = "poet-sandbox run silently locates or creates the project workspace at the detected Git root via poet-workspace, auto-detects Rust/Go/Node/Python toolchains via poet-sandbox-packs, and ignores stdin as policy."
check = "test crates/poet-sandbox-cli/tests/cli.rs::zero_config_run_auto_provisions_workspace_and_detects_toolchains"

[[claim]]
id = "c3"
text = "poet-sandbox diff, poet-sandbox apply, poet-sandbox discard and poet-sandbox receipt verify resolve the current project's latest kept copy or an explicit ID, enforce preview/conflict rules, clean up empty copies, and match poet-sandbox schema."
check = "test crates/poet-sandbox-cli/tests/cli.rs::zero_config_diff_apply_discard_and_receipt_verify_match_schema"

[[claim]]
id = "c4"
text = "poet-sandbox-hook parses compound POSIX shell pipelines, enforces exclude and zero-config vs require_policy rules, and preserves extra tool_input fields on PreToolUse rewrites."
check = "test crates/poet-sandbox-hook/tests/rules.rs::compound_shell_commands_are_claimed_when_all_segments_are_allowed_or_neutral"

[[claim]]
id = "c5"
text = "Automatic read-only build seeds support Rust, Go, Node and Python in single or compound commands, building strictly from isolated manifest-only skeletons with zero project code executed."
check = "test crates/poet-sandbox-hook/tests/seed_scripts.rs::rust_skeleton_stubs_every_rs_and_build_rs_and_keeps_manifests"

[[claim]]
id = "c6"
text = "poet-sandbox-hook install/uninstall idempotently manage agent JSON settings, poet-sandbox-hook mcp serves JSON-RPC 2.0 with path-confined patch reads, and poet-sandbox exec matches poet-sandbox schema."
check = "test crates/poet-sandbox-hook/tests/mcp.rs::full_mcp_lifecycle_and_patch_confinement"
+++

# Zero-Config CLI, Inline Grants, Compound Shell Hooks, and MCP Server

## Current State

`poet-sandbox` provides zero-config developer ergonomics and coding-agent integration alongside its full scripted subcommands:

- **Zero-config top-level CLI (`poet-sandbox run`, `diff`, `apply`, `discard`):**
  - `poet-sandbox run [OPTIONS] -- <PROGRAM> [ARGS...]` silently locates or creates the project's `poet-workspace` workspace at the nearest Git root (mounting the root at `/work` and running in `/work/<subdir>`), uses `policy.toml` if present or builds an offline default policy with auto-detected `poet-sandbox-packs` toolchains (`--no-detect` disables), and never reads stdin as policy. `--apply` and `--keep` are mutually exclusive.
  - Runs that produce reviewable writes automatically keep their CoW copy and report its ID; zero-change runs drop their temporary copy unless `--keep` is set. Zero-config auto-detected toolchains reuse the workspace `policy.lock` so subsequent runs stay offline.
  - `poet-sandbox diff`, `poet-sandbox apply`, and `poet-sandbox discard` default to the current project's latest kept copy (or an explicit ID), apply/discard directly without prompting (no `--yes` flag), preserve `--dry-run`/`--expect` preview binding and conflict checks (`workspace_changed`, `change_moved`), and auto-delete the kept copy once empty.
  - Repeatable `--allow-host <HOST>` and `--secret <NAME=HOST[,HOST...]>` flags merge into the effective policy through `poet_proxy::NetworkSection::new` (wildcards rejected on secrets; secret values always loaded from the system secret store, never argv/env).
  - Existing subcommands (`vm`, `native`, `kept`, `seed`, `policy`, `secret`, `toolchain`, `receipt`, `ready`, `schema`) keep full backward compatibility.
- **Coding-agent hook, `poet-sandbox exec`, and MCP server (`crates/poet-sandbox-hook`):**
  - Kept decoupled at the `poet-sandbox --json` CLI boundary with zero `unsafe` code. Environment configuration uses unified `POET_SANDBOX_HOOK_BIN`, `POET_SANDBOX_HOOK_FILTER`, and `POET_SANDBOX_HOOK_CONFIG` variables; `--json` errors print to stderr and usage/config errors exit with code 2.
  - **Compound POSIX shell parser (`shell.rs`):** parses `&&`, `||`, `|`, `|&`, `;`, `&`, subshells, redirections, heredocs, comments, `VAR=VAL` prefixes, and wrappers (`env`, `timeout`, `time`). Claims a command when at least one segment matches `commands` (or `"*"`), none matches `exclude`, and remaining segments are configured or neutral helpers. Defaults to zero-config offline execution (opt out via `require_policy = true` in `.poet-sandbox/hook.toml`).
  - **Multi-language automatic read-only build seeds (`seed.rs`):** computes 128-bit FNV-1a keyed seeds for Rust (`Cargo.lock`), Go (`go.mod` + `go.sum`), Node (`package.json` + lockfile), and Python (`uv.lock` / `requirements*.txt` / `pyproject.toml`). Each seed fills in an isolated manifest-only skeleton outside `/work` with zero project source or build scripts executed (`.rs`/`build.rs` stubbed; zero `.go`/`.js`/`.ts`/`.py`/`setup.py` copied; `--locked`, `go mod verify`, `--ignore-scripts`, `--only-binary=:all:` enforced). Warm runs mount seeds read-only and export offline env defaults (`${VAR:-default}`); obsolete seeds are pruned on lockfile changes and fill failures are recorded to avoid loops.
  - **Integrations:** `poet-sandbox-hook install`/`uninstall` idempotently update agent JSON settings (`--dry-run`, `--json`); `poet-sandbox exec` exposes the compound-shell + seed + optional `poet-filter` + patch/receipt flow directly via `poet-sandbox` (`outputs.exec`); `poet-sandbox-hook mcp` serves newline-delimited JSON-RPC 2.0 (`2024-11-05`) over stdio exposing `sandbox_exec`, `sandbox_status`, and path-confined `sandbox_read_patch`.

## Rationale & Trade-offs

- **Keeping `poet-workspace` behind zero-config `poet-sandbox run`:** preserves cross-process workspace holds and avoids polluting user repos with ad-hoc state directories, while eliminating manual workspace-init ceremony.
- **Manifest-only seed skeletons:** guarantees project code and untrusted build scripts cannot execute during online dependency fetching, ensuring the user's command session remains strictly offline on warm runs.
- **Decoupling `poet-sandbox-hook` via `poet-sandbox --json`:** keeps hook rules, shell parsing, and MCP framing testable offline without pulling hypervisor/VM internals into hook tests.

## Verification

- `c1`–`c3`: `crates/poet-sandbox-policy/tests/policy.rs` and `crates/poet-sandbox-cli/tests/cli.rs` verify inline grant validation, zero-config workspace/toolchain provisioning, and `diff`/`apply`/`discard`/`receipt verify` schema conformance.
- `c4`–`c6`: `crates/poet-sandbox-hook/tests/rules.rs`, `crates/poet-sandbox-hook/tests/seed_scripts.rs`, `crates/poet-sandbox-hook/tests/cli.rs`, and `crates/poet-sandbox-hook/tests/mcp.rs` verify compound shell parsing, multi-language manifest-only seed isolation, idempotent hook installation, `poet-sandbox exec`, and MCP stdio lifecycle/path confinement.

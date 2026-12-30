+++
id = "chrysopoet/ampoule/xrt9"
area = "product"
needs = ["chrysopoet/ampoule/zkbg", "chrysopoet/ampoule/yq9b"]

[[claim]]
id = "c1"
text = "ampoule-hook parses compound POSIX shell pipelines (&&, ||, |, ;, redirects, cd, subshells, env prefixes), enforces exclude and zero-config vs require_policy rules, and preserves extra tool_input fields on PreToolUse rewrites."
check = "test crates/ampoule-hook/tests/rules.rs::compound_shell_commands_are_claimed_when_all_segments_are_allowed_or_neutral"

[[claim]]
id = "c2"
text = "Automatic read-only build seeds support Rust, Go, Node (npm/pnpm/yarn) and Python in single or compound commands, exporting offline environment defaults on warm runs, pruning obsolete seeds on lockfile changes and recording fill failures."
check = "test crates/ampoule-hook/tests/rules.rs::rust_go_node_python_compound_command_creates_and_reuses_read_only_seeds"

[[claim]]
id = "c3"
text = "Every language seed fill script builds from an isolated manifest-only skeleton with zero project source files or build scripts executed, enforcing --locked, go mod verify, --ignore-scripts and --only-binary=:all:."
check = "test crates/ampoule-hook/tests/seed_scripts.rs::rust_skeleton_stubs_every_rs_and_build_rs_and_keeps_manifests"

[[claim]]
id = "c4"
text = "ampoule-hook install and uninstall idempotently update agent JSON settings while preserving unrelated hooks, support --dry-run and --json, and validate against ampoule-hook schema."
check = "test crates/ampoule-hook/tests/cli.rs::install_and_uninstall_round_trip_and_match_schema"

[[claim]]
id = "c5"
text = "ampoule-hook mcp serves JSON-RPC 2.0 over stdio exposing sandbox_exec, sandbox_status and path-confined sandbox_read_patch, and ampoule exec exposes the same runner through ampoule's CLI and JSON schema."
check = "test crates/ampoule-hook/tests/mcp.rs::full_mcp_lifecycle_and_patch_confinement"
+++
# Absorb sandboxed into ampoule-hook with compound shell, multi-language seeds and MCP server

## Context

The project previously maintained a standalone helper binary (`tools/sandboxed` in the root repository) to intercept coding-agent Bash commands via a `PreToolUse` hook and route them into `ampoule`. That prototype had four major limitations that prevented daily use and public release:

1. **Single simple commands only**: any compound shell expression (`&&`, `||`, `|`, `;`, redirections, `cd sub && cargo test`) was passed through to the unsandboxed host.
2. **Rust-only seeds**: automatic read-only build seeds existed only for Cargo (`Cargo.lock`), leaving Go, Node and Python builds to re-download and rebuild dependencies on every isolated run.
3. **Separate repo & manual setup**: living outside `ampoule` required separate installation, manual JSON settings edits, and an existing workspace policy file before any command would be claimed.
4. **Single-agent protocol**: only a single hook protocol existed, with no generic CLI entry point (`ampoule exec`) or Model Context Protocol (MCP) server for other local or remote coding agents.

## Current State

Absorb `tools/sandboxed` into a new workspace crate **`crates/ampoule-hook`** inside `ampoule`, exposing both a dedicated `ampoule-hook` binary and a generic `ampoule exec` subcommand in `ampoule-cli`, while keeping `ampoule-hook` decoupled at the public `ampoule --json` CLI boundary (`allowed("ampoule-hook") = &[]`, zero `unsafe` code):

1. **Compound POSIX shell parser and hook rules (`shell.rs`, `decide`)**:
   - Parse compound pipelines (`&&`, `||`, `|`, `|&`, `;`, `&`, newlines), subshells, brace groups, redirections, heredocs, comments, leading `VAR=VAL` assignments, and wrapper commands (`env`, `timeout`, `time`).
   - Claim a compound command whenever at least one segment matches `commands` (or `"*"`), no segment matches `exclude`, and every other segment is either configured or a neutral shell helper (`cd`, `pwd`, `echo`, `true`, `false`, `head`, `tail`, `grep`, `sort`, `tee`, etc.).
   - Support zero-config offline execution in uninitialized Git repositories by default (opt out via `require_policy = true`), reading `.ampoule/hook.toml` with `.claude/sandboxed.toml` as a legacy fallback.
   - Add `--allow-host` and `--auto-detect` to `ampoule vm session` so zero-config sessions automatically detect Rust, Go, Node and Python toolchains just like `ampoule run`.
2. **Multi-language automatic read-only build seeds (`seed.rs`)**:
   - Detect every seedable language invoked in simple or compound commands and plan deterministic 128-bit FNV-1a keyed seeds for **Rust** (`Cargo.lock`), **Go** (`go.mod` + `go.sum`), **Node** (`package.json` + `package-lock.json` / `npm-shrinkwrap.json` / `pnpm-lock.yaml` / `yarn.lock`), and **Python** (`uv.lock` / `requirements.txt` / `requirements-dev.txt` / `pyproject.toml`).
   - Fill every seed from an isolated manifest-only skeleton outside `/work` with zero project code executed (`.rs` and `build.rs` stubbed; zero `.go`, `.js`/`.ts`, `.py`, or `setup.py` files copied; `--locked`, `go mod verify`, `--ignore-scripts`, and `--only-binary=:all:` enforced). In zero-config mode (`policy` absent), only the isolated manifest-only fill session grants the language's official read-only package registry hosts while the user command session stays strictly offline.
   - Mount seeds read-only under a per-run CoW overlay (which `ampoule` automatically excludes from the reviewed patch) and export offline defaults (`CARGO_NET_OFFLINE=true`, `GOPROXY=off`, `GOSUMDB=off`, `npm_config_offline=true`, `PIP_NO_INDEX=1`, `UV_OFFLINE=1`, `VIRTUAL_ENV`, `PATH`) with `${VAR:-default}` so explicit caller overrides still work.
   - Prune superseded seeds when lockfiles change and record fill failure marks so broken fills do not repeat until the lockfile changes.
3. **Hook installer, generic `ampoule exec` and MCP stdio server (`install.rs`, `exec.rs`, `mcp.rs`)**:
   - `ampoule-hook install` / `uninstall` idempotently merges the `PreToolUse` Bash hook into an agent's JSON settings file (preserving all unrelated settings and hooks) and initializes `.ampoule/hook.toml`, with `--dry-run` and `--json`.
   - `ampoule exec` exposes the same compound shell + multi-language seed + optional `condenser` + patch/receipt runner directly from `ampoule`, with `outputs.exec` documented in `ampoule schema`.
   - `ampoule-hook mcp` serves newline-delimited JSON-RPC 2.0 (`2024-11-05`) over stdio with `sandbox_exec`, `sandbox_status`, and `sandbox_read_patch` (strictly confined to `<data_dir>/runs/`).

## Consequences

- Agents and developers get one workspace (`ampoule`) for CLI execution, `PreToolUse` hooks, automatic multi-language read-only seeds, and MCP integration.
- All hook classification, seed planning, fill skeleton isolation, settings merging, and MCP protocol behavior are deterministically verified offline without booting a VM, while real VM sessions reuse ampoule's existing read-only seed mount and zero-config toolchain detection.
- `tools/sandboxed` in the root repository is retired and superseded by `crates/ampoule-hook`.

# ADR chrysopoet/ampoule/xrt9: Absorb sandboxed into ampoule-hook with compound shell, multi-language seeds and MCP server

## Context

The project previously maintained a standalone helper binary (`tools/sandboxed` in the root repository) to intercept coding-agent Bash commands via a `PreToolUse` hook and route them into `ampoule`. That prototype had four major limitations that prevented daily use and public release:

1. **Single simple commands only**: any compound shell expression (`&&`, `||`, `|`, `;`, redirections, `cd sub && cargo test`) was passed through to the unsandboxed host.
2. **Rust-only seeds**: automatic read-only build seeds existed only for Cargo (`Cargo.lock`), leaving Go, Node and Python builds to re-download and rebuild dependencies on every isolated run.
3. **Separate repo & manual setup**: living outside `ampoule` required separate installation, manual JSON settings edits, and an existing workspace policy file before any command would be claimed.
4. **Single-agent protocol**: only a single hook protocol existed, with no generic CLI entry point (`ampoule exec`) or Model Context Protocol (MCP) server for other local or remote coding agents.

## Decision

Absorb `tools/sandboxed` into a new workspace crate **`crates/ampoule-hook`** inside `ampoule`, exposing both a dedicated `ampoule-hook` binary and a generic `ampoule exec` subcommand in `ampoule-cli`, while keeping `ampoule-hook` decoupled at the public `ampoule --json` CLI boundary (`allowed("ampoule-hook") = &[]`, zero `unsafe` code):

1. **Compound POSIX shell parser and hook rules (`shell.rs`, `decide`)**:
   - Parse compound pipelines (`&&`, `||`, `|`, `|&`, `;`, `&`, newlines), subshells, brace groups, redirections, heredocs, comments, leading `VAR=VAL` assignments, and wrapper commands (`env`, `timeout`, `time`).
   - Claim a compound command whenever at least one segment matches `commands` (or `"*"`), no segment matches `exclude`, and every other segment is either configured or a neutral shell helper (`cd`, `pwd`, `echo`, `true`, `false`, `head`, `tail`, `grep`, `sort`, `tee`, etc.).
   - Support zero-config offline execution in uninitialized Git repositories by default (opt out via `require_policy = true`), reading `.ampoule/hook.toml` with `.claude/sandboxed.toml` as a legacy fallback.
   - Add `--allow-host` and `--auto-detect` to `ampoule vm session` so zero-config sessions automatically detect Rust, Go, Node and Python toolchains just like `ampoule run`.
2. **Multi-language automatic read-only build seeds (`seed.rs`)**:
   - Detect every seedable language invoked in simple or compound commands and plan deterministic 128-bit FNV-1a keyed seeds for **Rust** (`Cargo.lock`), **Go** (`go.mod` + `go.sum`), **Node** (`package.json` + `package-lock.json` / `npm-shrinkwrap.json` / `pnpm-lock.yaml` / `yarn.lock`), and **Python** (`uv.lock` / `requirements.txt` / `requirements-dev.txt` / `pyproject.toml`).
   - Fill every seed from an isolated manifest-only skeleton outside `/work` with zero project code executed (`.rs` and `build.rs` stubbed; zero `.go`, `.js`/`.ts`, `.py`, or `setup.py` files copied; `--locked`, `-mod=readonly`, `--ignore-scripts`, and `--only-binary=:all:` enforced).
   - Mount seeds read-only under a per-run CoW overlay (which `ampoule` automatically excludes from the reviewed patch) and export offline defaults (`CARGO_NET_OFFLINE=true`, `GOPROXY=off`, `npm_config_offline=true`, `PIP_NO_INDEX=1`, `UV_OFFLINE=1`, `VIRTUAL_ENV`, `PATH`) with `${VAR:-default}` so explicit caller overrides still work.
   - Prune superseded seeds when lockfiles change and record fill failure marks so broken fills do not repeat until the lockfile changes.
3. **Hook installer, generic `ampoule exec` and MCP stdio server (`install.rs`, `exec.rs`, `mcp.rs`)**:
   - `ampoule-hook install` / `uninstall` idempotently merges the `PreToolUse` Bash hook into an agent's JSON settings file (preserving all unrelated settings and hooks) and initializes `.ampoule/hook.toml`, with `--dry-run` and `--json`.
   - `ampoule exec` exposes the same compound shell + multi-language seed + optional `condenser` + patch/receipt runner directly from `ampoule`, with `outputs.exec` documented in `ampoule schema`.
   - `ampoule-hook mcp` serves newline-delimited JSON-RPC 2.0 (`2024-11-05`) over stdio with `sandbox_exec`, `sandbox_status`, and `sandbox_read_patch` (strictly confined to `<data_dir>/runs/`).

## Consequences

- Agents and developers get one workspace (`ampoule`) for CLI execution, `PreToolUse` hooks, automatic multi-language read-only seeds, and MCP integration.
- All hook classification, seed planning, fill skeleton isolation, settings merging, and MCP protocol behavior are deterministically verified offline without booting a VM, while real VM sessions reuse ampoule's existing read-only seed mount and zero-config toolchain detection.
- `tools/sandboxed` in the root repository is retired and superseded by `crates/ampoule-hook`.

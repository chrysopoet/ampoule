# poet-sandbox-hook

Coding-agent integration for [poet-sandbox](../../README.md): routes agent builds, tests and compound shell pipelines into poet-sandbox's isolated Linux VM, prepares automatic read-only build seeds for Rust, Go, Node and Python, and returns writes as a reviewable Git patch with a signed receipt.

## Capabilities

- **PreToolUse shell hook (`poet-sandbox-hook hook`)**: supports both standard (`tool_name`/`tool_input`) and camelCase protojson (`toolCall.name == "run_command"` / `overwrite.CommandLine`, skipping `IsDaemon: true`) hook payloads; parses compound POSIX shell pipelines (`&&`, `||`, `|`, `|&`, `;`, redirections, heredocs, `cd`, subshells, `VAR=VAL` prefixes and `env`/`timeout` wrappers), resolves leading `cd <dir> &&` targets and explicit project/manifest path flags (`cargo --manifest-path`, `go -C`, `npm`/`pnpm --prefix`, `yarn --cwd`, `uv --project`) to the target repository root before VM launch (passing multi-repo or out-of-repo commands through cleanly), walks up to the repository root for `.poet-sandbox/hook.toml` (falling back to `.ampoule/hook.toml`, with optional `--default-config FILE` fallback), claims matching commands inside Git repositories (with zero-config offline support by default, or `require_policy = true`), and forwards unclaimed or excluded commands to `--then`.
- **Automatic multi-language read-only build seeds (`poet-sandbox-hook run`, `poet-sandbox exec`)**:
  - **Rust** (`Cargo.lock`): stubs every `.rs` / `build.rs` file (zero project code runs during fill), populates `.poet-sandbox-seed/cargo` (`CARGO_HOME`) and compiled external crate units in `target/debug/build/<crate>`, and exports `CARGO_NET_OFFLINE=true` on warm runs.
  - **Go** (`go.mod` + `go.sum`): copies only module files (zero `.go` sources), runs `go mod download && go mod verify` into `.poet-sandbox-seed/go`, and exports `GOMODCACHE`, `GOCACHE`, `GOPATH`, `GOPROXY=off` and `GOSUMDB=off`.
  - **Node** (`package.json` + `package-lock.json` / `npm-shrinkwrap.json` / `pnpm-lock.yaml` / `yarn.lock`): copies only manifests and lockfiles, installs with `--ignore-scripts` into `.poet-sandbox-seed/npm` and `node_modules`, and exports `npm_config_offline=true`.
  - **Python** (`uv.lock` / `requirements.txt` / `requirements-dev.txt` / `pyproject.toml`): copies only dependency manifests (zero `.py` or `setup.py` files), installs binary wheels only (`--only-binary=:all:`) into `.poet-sandbox-seed/python`, and exports `VIRTUAL_ENV`, `PIP_NO_INDEX=1` and `UV_OFFLINE=1`.
- **Hook installer (`poet-sandbox-hook install` / `uninstall`)**: idempotently updates an agent's JSON settings file (preserving all unrelated keys and hooks) and initializes `.poet-sandbox/hook.toml`, with `--dry-run` and `--json`.
- **MCP stdio server (`poet-sandbox-hook mcp`)**: zero-dependency JSON-RPC 2.0 server exposing `sandbox_exec`, `sandbox_status` and `sandbox_read_patch` (strictly confined to the run patches directory).

## Usage

```sh
# Preview installing the PreToolUse Bash hook and default .poet-sandbox/hook.toml
poet-sandbox-hook install --settings .agent/settings.local.json --dry-run

# Run a compound command directly via poet-sandbox-hook or generic `poet-sandbox exec`
poet-sandbox-hook run -- "cd crates/foo && cargo test | tail -n 20"
poet-sandbox exec -- "go test ./... && pytest -q"

# Start the MCP stdio server for local or remote coding agents
poet-sandbox-hook mcp --dir /path/to/repo

# Inspect JSON schemas for config, hook, run, install, MCP tools and error codes
poet-sandbox-hook schema
```

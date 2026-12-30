+++
id = "chrysopoet/ampoule/ebds"
area = "interfaces"
needs = ["chrysopoet/ampoule/cz6e", "chrysopoet/ampoule/ku5f"]

[[claim]]
id = "c1"
text = "ampoule-policy merges inline host rules and host-bound secret bindings through spile validation, rejecting wildcards on secrets and never accepting secret values in policy inputs."
check = "test crates/ampoule-policy/tests/policy.rs::inline_grants_merge_and_enforce_spile_rules"

[[claim]]
id = "c2"
text = "ampoule run silently locates or creates the project workspace at the detected Git root via workroom without workroom CLI or a policy file, auto-detects Rust/Go/Node/Python toolchains via ampoule-packs, and ignores stdin as policy."
check = "test crates/ampoule-cli/tests/cli.rs::zero_config_run_auto_provisions_workspace_and_detects_toolchains"

[[claim]]
id = "c3"
text = "ampoule diff, ampoule apply, ampoule discard and ampoule receipt verify resolve the current project's latest kept copy or an explicit ID, enforce preview/conflict rules, clean up empty copies, and match ampoule schema."
check = "test crates/ampoule-cli/tests/cli.rs::zero_config_diff_apply_discard_and_receipt_verify_match_schema"
+++
# Zero-config CLI: run, diff, apply, discard and inline grants

## Context

Previously, running a first command in the VM sandbox required initializing a workspace with `workroom init` (or passing `--init`), naming `--workspace <DIR>`, optionally writing a `policy.toml` via `ampoule policy init`, running `ampoule vm session --keep` to preserve writes, and passing a 32-character hex ID to `ampoule kept show`, `ampoule kept patch`, `ampoule kept apply` or `ampoule kept discard`.

For standalone developers and coding agents using `ampoule` in the first 60 seconds, that ceremony blocks zero-config adoption while existing `vm`, `kept`, `policy`, `secret`, `seed`, `toolchain`, `native`, `receipt`, `ready` and `schema` subcommands must remain intact for scripts and multi-project suites.

## Current State

1. **Concise top-level verbs alongside existing commands.**
   - `ampoule run [OPTIONS] -- <PROGRAM> [ARGS...]` runs a command in a Belljar CoW world over the current project.
     - When `--workspace <DIR>` is omitted, `ampoule` resolves the current directory and silently locates or creates the project's workspace at the nearest Git repository root (or the directory itself when not in Git) via `workroom`'s `locate_or_create` library call. No `workroom` binary or `--init` flag is required, while shared workspace holds remain enforced.
     - When run from a subdirectory of the detected Git root, the world mounts the Git root at `/work` and runs `<PROGRAM>` in `/work/<relative-subdir>`.
     - When `--policy <FILE>` is omitted, `ampoule run` uses the workspace's `policy.toml` if present; otherwise it constructs the offline default policy (`hosts = []`, `secrets = []`) and automatically populates `toolchains` from `ampoule_policy::detect` (`ampoule-packs` marker detection for Rust + userland, Go, Node and Python), unless `--no-detect` is passed. Unlike `vm run`, `ampoule run` never parses standard input as policy TOML so piped scripts and hooks work without flags.
     - Without `--apply`, if the run produces any reviewable changes (or `--keep` is set), the CoW copy is kept automatically and its ID is returned in `kept` and reported on stderr so review verbs work immediately. Read-only runs with zero changes drop their temporary copy unless `--keep` is passed.
   - `ampoule diff [ID | PATHS...] [--id <ID>] [--workspace <DIR>] [--stat]` shows the pending unified Git patch (falling back to `+ / ~ / -` lines outside Git or with `--stat`) for the latest kept copy of the current project (or an explicit kept copy ID).
   - `ampoule apply [ID | PATHS...] [--id <ID>] [--workspace <DIR>] [--dry-run | --expect <FILE>] [--yes]` applies the pending changes of the latest kept copy (or an explicit ID) to the project using the same per-path conflict checks (`workspace_changed`, `change_moved`, exit 2 on refusal) and preview binding (`--dry-run` / `--expect`) as `ampoule kept apply`. When all changes apply cleanly and zero pending changes remain, the now-empty kept copy is deleted automatically.
   - `ampoule discard [ID | PATHS...] [--id <ID>] [--workspace <DIR>] [--dry-run | --expect <FILE>] [--yes]` discards pending changes from the latest kept copy (or an explicit ID) using the same conflict rules (`Conflicts::Skip` for bulk discard, `Conflicts::Take` for named paths) and cleans up the kept copy when zero pending changes remain.
   - `ampoule receipt verify` (already top-level under `receipt`) verifies the `--json` output of `ampoule run` directly, including the touchmark boundary log and hybrid Ed25519 + ML-DSA-65 signature.

2. **Inline network and secret grants without hand-written TOML.**
   - `ampoule run` accepts repeatable `--allow-host <HOST>` and `--secret <NAME=HOST[,HOST...]>` flags.
   - `ampoule_policy::PolicyFile::apply_inline_grants` merges inline host rules and secret bindings into the effective `PolicyFile` through `spile::NetworkSection::new`, enforcing all policy rules (wildcards allowed in `--allow-host`, exact hostnames only in `--secret`, secret names validated, and exact bound hosts added to allowed hosts).
   - Secret values are never accepted on the command line; `Policy::from_file` reads them from the workspace's system secret store (Keychain on macOS), failing with `secret_missing` (exit 2) when unset.

3. **Workspace lock reuse for zero-config auto-detected toolchains.**
   - When `Vm::prepare` runs with `Source::Default` and non-empty `toolchains`, it resolves and pins packs against the workspace's `policy.lock` path while preserving `Source::Default.lock() == None` and receipt `policy = "default"`. Subsequent zero-config runs reuse cached packs offline without re-installing.

4. **Schema and backward compatibility.**
   - `ampoule schema` publishes `outputs.run` (matching `outputs.vm_run` plus nullable `kept`) and `outputs.diff`; `ampoule apply` and `ampoule discard` conform to `outputs.kept_apply`, `outputs.kept_discard` and `outputs.kept_preview`.
   - All existing subcommands (`vm`, `native`, `kept`, `seed`, `policy`, `secret`, `toolchain`, `receipt`, `ready`, `schema`) retain their behavior and schemas.

## Consequences

- A new user in an uninitialized Git repository can run `ampoule run -- <cmd>`, inspect changes with `ampoule diff`, apply or discard with `ampoule apply` / `ampoule discard`, grant single-run hosts/secrets inline, and verify receipts with `ampoule --json run -- <cmd> | ampoule receipt verify` without touching `workroom` or TOML.
- Multi-project suites still share `workroom` workspace registration and process-safe holds.
- Rejected alternatives:
  - *Removing `workroom` and storing ad-hoc `.ampoule/` directories inside repos:* rejected because it breaks shared workspace holds and pollutes user repositories.
  - *Accepting secret values via `--secret NAME=VALUE` or reading env vars automatically:* rejected because it violates the secret-protection principle (argv/env leakage) and breaks host-bound secret substitution.
  - *Changing `ampoule vm run` to auto-init without `--init` or stop reading stdin policy:* rejected to preserve backward compatibility with existing scripts and tests.

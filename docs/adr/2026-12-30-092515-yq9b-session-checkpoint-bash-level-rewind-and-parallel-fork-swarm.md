+++
id = "chrysopoet/ampoule/yq9b"
area = "interfaces"
needs = ["chrysopoet/ampoule/ebds", "chrysopoet/ampoule/nm3g"]

[[claim]]
id = "c1"
text = "LayerWorkspace checkpoints snapshot overlay upper state (files, directories, symlinks, whiteouts), list checkpoints, and rewind atomically while preserving the checkpoint and refreshing mtimes."
check = "test crates/ampoule-clone/src/layer.rs::checkpoints_save_list_and_rewind_bash_writes"

[[claim]]
id = "c2"
text = "ampoule session checkpoint, checkpoints, rewind and run manage checkpoints on the current project's latest kept copy or an explicit ID, undo filesystem writes on rewind, and match ampoule schema."
check = "test crates/ampoule-cli/tests/cli.rs::session_checkpoint_and_rewind_cli_match_schema"

[[claim]]
id = "c3"
text = "ampoule fork, ampoule swarm and extended vm session JSONL ops validate inputs before workspace creation, publish schemas via ampoule schema, and match the schema snapshot."
check = "test crates/ampoule-cli/tests/cli.rs::fork_swarm_and_session_protocol_match_schema"
+++
# Session checkpoint, bash-level rewind, and parallel fork/swarm CLI

## Context

Ampoule's libraries already provide warm-world snapshots, parallel swarms (`Session::keep`, `Session::keep_writable`, `Session::swarm`, ADR `nm3g`), speculative forks (`Session::fork`, `Session::adopt`, `Session::discard`, ADR `gbuq`), and overlay copy-on-write workspaces (`ampoule-clone::LayerWorkspace`, ADR `cz6e`), while ADR `ebds` added zero-config `ampoule run`, `diff`, `apply` and `discard`.

However, two differentiating Phase 3 capabilities remain inaccessible from the CLI:
1. **Session checkpoint and bash-level rewind:** Users and agents cannot snapshot a CoW session layer before risky shell commands and roll back arbitrary filesystem side effects (file edits, additions, deletions/whiteouts) in milliseconds.
2. **Parallel fork and swarm CLI verbs:** Warm-world cloning (`Session::keep` + `Session::swarm` / `Session::fork`) is library-only (`chrysopoet/ampoule/swarm-command`), leaving no ergonomic CLI or JSONL session commands for branching a paused world across parallel inputs.

## Current State

1. **CoW layer checkpoints and bash-level rewind in `ampoule-sandbox` and `ampoule-clone`.**
   - `ampoule_sandbox::Workspace` gains `checkpoint(&self, name)`, `checkpoints(&self)`, and `rewind(&mut self, name)` with `CheckpointInfo` (`name`, `made`, `pending`) and `is_checkpoint_name` validation (`[A-Za-z0-9._-]`, 1–64 bytes, no `.` or `..`, no path separators).
   - `ampoule_clone::LayerWorkspace` stores named checkpoints under `<copy>/checkpoints/<name>/{upper,meta.json}` using CoW copies (`clonefile` on APFS where supported) preserving overlayfs special files (whiteouts, opaque xattrs, override xattrs, symlinks, modes).
   - `rewind(&mut self, name)` replaces `layer/upper` from `<copy>/checkpoints/<name>/upper`, clears `layer/work`, updates restored entry modification times so `belljar`'s incremental `refresh_shared` always picks up rewound files, preserves the checkpoint for repeated rewinds, and takes the layer mutation lock (and session lease when not already held by the active session).
   - `ampoule_sandbox::Session` forwards `checkpoint`, `checkpoints` and `rewind` directly to the session's open workspace so live multi-command VM sessions can checkpoint and rewind mid-session.

2. **Ergonomic `ampoule session` verbs.**
   - `ampoule session checkpoint <NAME> [--id ID] [--workspace DIR] [--json]` snapshots the current project's latest kept copy (or explicit ID).
   - `ampoule session checkpoints [--id ID] [--workspace DIR] [--json]` lists saved checkpoints on that copy.
   - `ampoule session rewind <NAME> [--id ID] [--workspace DIR] [--json]` rewinds the kept copy back to `<NAME>`, undoing all bash writes since the checkpoint.
   - `ampoule session run [--id ID] [--workspace DIR] [--policy FILE] [--allow-host HOST]... [--secret NAME=HOST]... [--no-detect] [--timeout D] [--json] -- <PROGRAM> [ARGS...]` executes another command on top of the current project's kept copy so shell scripts and users can chain `run -> session checkpoint -> session run -> diff -> session rewind -> apply`.

3. **Top-level `ampoule swarm` and `ampoule fork` verbs.**
   - `ampoule swarm [--workspace DIR] [--policy FILE] [--allow-host HOST]... [--secret NAME=HOST]... [--no-detect] [--writable] [--timeout D] [--input TEXT]... [--inputs-file FILE] [--json] -- <PROGRAM> [ARGS...]` boots one warm Belljar world, keeps it via `Session::keep` / `Session::keep_writable` when `<PROGRAM>` pauses reading stdin, fans out one parallel clone per input via `Session::swarm`, and outputs each clone's outcome, memory usage, changeset, and signed receipt (`outputs.swarm`).
   - `ampoule fork [--workspace DIR] [--policy FILE] [--allow-host HOST]... [--secret NAME=HOST]... [--no-detect] [--writable] [--timeout D] [--priority background|utility] --call TEXT [--actual TEXT] [--json] -- <PROGRAM> [ARGS...]` keeps one warm world, starts a speculative fork via `Session::fork` on `--call`, and adopts it against `--actual` (defaulting to `--call`), outputting `outputs.fork` (either matched outcome/usage/signed receipt or speculative miss reason).

4. **Extended `ampoule vm session` JSONL protocol and `ampoule schema`.**
   - `vm session` retains backward compatibility for plain `{"argv": [...]}` lines and adds structured `op` lines: `checkpoint`, `rewind`, `keep`, `swarm`, `fork`, `adopt`, and `discard_forks`, with corresponding typed events (`checkpointed`, `rewound`, `kept_world`, `kept_ended`, `clone`, `swarm_done`, `forked`, `adopted`, `discarded_forks`).
   - `ampoule schema` publishes schemas for `outputs.session_checkpoint`, `outputs.session_checkpoints`, `outputs.session_rewind`, `outputs.swarm`, `outputs.fork`, and the extended `vm_session_command` / `vm_session_event` shapes.

## Consequences

- Users and scripts get instant bash-level filesystem rewind and millisecond warm-world parallel branching directly from the `ampoule` CLI, backed by signed per-clone receipts and JSON schemas.
- Checkpoints stay isolated inside the kept copy's directory and are automatically cleaned up when the kept copy is deleted after `ampoule apply` or `ampoule discard`.
- Rejected alternatives:
  - *Using `git stash` or commits inside the user's repository for checkpoints:* rejected because it mutates the host repository and cannot undo untracked/ignored or non-Git writes safely inside the sandbox.
  - *Starting separate cold VMs for `ampoule swarm`:* rejected because it defeats the warm-world memory sharing and millisecond fork latency established in ADRs `nm3g` and `gbuq`.

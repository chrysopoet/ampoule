# Running and reviewing a project

## Zero-config run and review

In any Git repository with no policy file and no `poet-workspace` CLI installed, `poet-sandbox run` finds the repository root, initializes project storage silently, auto-detects Rust, Go, Node and Python toolchains, runs offline over a copy-on-write clone, and keeps pending changes for review:

```sh
poet-sandbox --json run -- sh -c 'echo reviewed > review.txt' | tee /tmp/run.json | poet-sandbox receipt verify
poet-sandbox diff
poet-sandbox apply --dry-run --json > "$HOME/poet-sandbox-review.json"
poet-sandbox apply --expect "$HOME/poet-sandbox-review.json"
```

Pass `--allow-host HOST` (repeatable) and `--secret NAME=HOST[,HOST...]` (repeatable; secret values stay in the Keychain) for one-off grants without editing a policy file. Use `poet-sandbox diff --stat` for a path summary, `poet-sandbox discard` to drop pending changes, or `--apply` on `poet-sandbox run` to apply directly (`--apply` and `--keep` cannot be combined). When all pending changes are applied or discarded, the kept copy is cleaned up automatically. All full `vm`, `kept`, `policy`, `seed`, `secret`, `toolchain` and `receipt` subcommands remain available for multi-project workflows.

## Session checkpoints, bash-level rewind, swarm and fork

To undo destructive bash writes inside a kept session without touching the project, save named copy-on-write checkpoints and rewind before applying:

```sh
poet-sandbox session run -- sh -c 'echo v1 > app.txt; echo ok > added.txt'
poet-sandbox session checkpoint before-break
poet-sandbox session run -- sh -c 'echo broken > app.txt; echo junk > bad.tmp; rm keep.txt'
poet-sandbox session rewind before-break
poet-sandbox diff
poet-sandbox apply
```

`poet-sandbox session checkpoints` lists saved checkpoints on the current project's latest kept copy (or an explicit `--id`). Inside a live `poet-sandbox vm session`, send `{"op":"checkpoint","name":"..."}`, `{"op":"checkpoints"}` and `{"op":"rewind","name":"..."}` on standard input; rewinding restores the upper layer, invalidates warm-world sources and forks, and refreshes the running guest before the next command.

To fan out parallel isolated clones or speculate on a next call from a single warm `poet-vm` snapshot, pass one `--input` per clone to `poet-sandbox swarm` (add `--writable` for per-clone changesets) or `--call` (and optional `--actual`) to `poet-sandbox fork`:

```sh
poet-sandbox --json swarm --input alpha --input beta --input gamma --input delta -- sh -c 'read line; echo "clone:$line"'
poet-sandbox --json fork --call alpha -- sh -c 'read line; echo "fork:$line"'
```

Every clone and matched fork carries a signed receipt verifiable with `poet-sandbox receipt verify`. Validate all outputs and session protocol lines against `poet-sandbox schema` (`outputs.session_checkpoint`, `outputs.session_checkpoints`, `outputs.session_rewind`, `outputs.swarm`, `outputs.fork`, `input.vm_session_command`, `outputs.vm_session_event`).

## Check a run before launching

Run `poet-sandbox ready native --dir .` or `poet-sandbox ready vm --dir . --policy policy.toml --json`. Inspection returns 0 even when prerequisites are missing. Check `ready` and `next`. The report checks platform, helper, directory, VM registration and cached pack metadata. A missing pack may be installed on first use. Inspection skips installation, guest execution, key access, runtime permission checks and image verification. Without an explicit VM policy it checks the workspace policy or defaults. For piped automation pass the same file to both commands.

## Interpret a VM result

In a registered disposable project on a prepared Mac, set `policy` to an absolute path outside the project containing `memory_mib = 512` and `cpus = 2` on separate lines. Save the output outside the project. These examples use jq.

```sh
results=$(mktemp -d)
poet-sandbox --json vm run --workspace . --policy "$policy" -- true > "$results/ok.json" &&
  jq -e '.outcome.exit.code == 0' "$results/ok.json"
poet-sandbox --json vm run --workspace . --policy "$policy" -- sh -c 'exit 7' > "$results/nonzero.json" &&
  jq -e '.outcome.exit.code == 7' "$results/nonzero.json"
```

Check the launcher first. A refusal can return an error on stderr. A completed launch can return 0 while the guest exits 7. Check `outcome.exit` for code, signal, timeout or failure to start, and `outcome.truncated` before using captured output. Keep the receipt and signature with the result. A receipt records the run. Check `applied` and the launcher status separately because a partial apply exits 2 and can leave changes in the source.

When a `poet-vm` command times out, the receipt retains output already collected. Cancellation discards that command's write layer, so even a file the command read back before the timeout can be absent from the changeset.

A plain run drops its copy. Use a kept session to inspect a change before writing it to the project.

```sh
printf '%s\\n' '{"argv":["sh","-c","echo reviewed > /work/review.txt"]}' |
  poet-sandbox vm session --keep --workspace . --policy "$policy" > "$results/events.jsonl" &&
  id=$(jq -er 'select(.event == "finished") | .kept' "$results/events.jsonl") &&
  poet-sandbox --json kept apply "$id" review.txt --dry-run
```

Check the command exit event before applying. Validate each event against `outputs.vm_session_event` from `poet-sandbox schema`. The run and preview schemas are `outputs.vm_run` and `outputs.kept_preview`. Include the document's shared definitions when validating.

## Review a kept copy

Set `id` to an ID from `poet-sandbox kept list`. Save a preview outside the project. Check the source, operation, selected paths and descendants before continuing.

```sh
poet-sandbox kept show "$id"
poet-sandbox kept apply "$id" docs --dry-run --json > "$HOME/poet-sandbox-review.json"
poet-sandbox kept apply "$id" docs --expect "$HOME/poet-sandbox-review.json"
```

Use the same options for `discard` and `delete`. Deletion removes the entire copy. Bulk operations under `poet-sandbox kept` need confirmation or `--yes`. Named discard restores the source version even on a conflict. Bulk discard skips conflicts. The preview binds the operation, requested paths and the copy's full pending listing, including entry change times. A change elsewhere in the listing can require a fresh preview. Source edits can still cause per-path conflicts.

On apply exit 2 with a JSON result, read `applied`, `refused`, `status`, `remaining` and `inspect`. Keep your source edits. Inspect the remaining changes, reconcile conflicts and preview again. If you choose the source version for one path, discard only that path in the copy. Retry only the remaining paths by name. A later source edit to a previously applied path can make it appear again as a conflict in a bulk apply. An error on stderr before a result requires correcting the request first.

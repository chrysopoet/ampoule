# ampoule-vm

## VM sockets on Unix

Each session keeps its runner, relay and port sockets in a private directory
with mode `0700`. If the relay path would reach 100 bytes under the system
temporary directory, the session creates this directory under `/tmp`.
Only the sockets and runner scratch files move. The session removes the
directory on close, on drop or if startup fails.

## Execute a scoped step

Use `Vm::scoped_step` with the trusted catalog and Compounder’s bound
`requirements().steps[index]`. Resolve exactly one resource for that step.
Use the same revision as the executor and a unique operation number.

| Resource | Action | Required host launch permission |
|---|---|---|
| Workspace file | Read | /usr/bin/cat |
| Absent layer file | Create | /usr/bin/touch |
| Exact host | Fetch HTTP root | /usr/bin/wget |

The host resolves the whole current grant twice, including after boot.
Return None for a missing right, an unsupported effect, an ambiguous union
or a stale plan. Pin the root image and freeze the workspace and policy
through execution. This interface grants fixed tools only. It cannot
mediate arbitrary programs, individual syscalls, clocks or randomness.
Fetch allows one host under Spile’s normal port rules, including redirects
within that authority. Reject policies requiring path-level network checks.
Preparation and any pack installation need separate authorization.

The VM discards the layer. The policy field includes the source followed
by `/v1/revision/step`. Sign the returned receipt before sharing it.
The signed guest fixture in `ampoule-consumer/tests/vm_library/effects.rs`
checks refused launches, destinations, stale revisions and tampered evidence.

## Review a named session

An external harness calls `review::Named::open` with its unique name and
a fresh prepared workspace without external grants or seeds. For each
`exec`, supply a revision naming complete input and permission evidence.
Retain the returned session. On `finish` the guest stops and each action
names the command at the same index in the original receipt. The name
and revisions belong to the host and are outside the receipt signature.
Keep the action list private. It includes ignored paths for undo.

`Review::rewind` discards the latest action from the private copy.
The receipt remains the historical execution record. Changes must be
disjoint from earlier pending edits. An overlap ends review without
publishing. This covers workspace changes only. It cannot rewind a running
process or undo changes already published.

Use `discard` for the whole copy or `apply` for a successful, reviewed
single-path action. Check the returned refusals. Apply consumes the review
and drops all other pending work. This limits the operation to one path
because workspace apply resolves conflicts per path. The host must keep
the copy exclusive, revalidate all remaining read revisions and permissions,
and hold that authority through apply. A failed check prevents publication.

For a composed file read, the trusted host prepares its usual policy and
calls `Vm::guarded_read` with a host operation number, absolute guest path,
deadline and cancellation flag. The host checks the exact file and request
before opening a disposable session and again before running `/usr/bin/cat`.
The host remains responsible for link resolution, trusted tool paths and
revocation during execution. The adapter never applies or retries. Check
the guest exit and truncation flag before accepting output. The operation
number accompanies the receipt locally, outside its signed content.

The VM sandbox composed for a caller ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): the command calls it, and so does another product, so both run the same composition. It decides nothing the core decides; it puts the adapters together and orders the work. Unix only, as the VM sandbox is; elsewhere it has only `VmError`, `Secrets` and `system_store`.

It depends on the core ([`ampoule-sandbox`](../ampoule-sandbox/README.md)), the policy, the locations, the receipt, the toolchain packs ([`ampoule-potion`](../ampoule-potion/README.md)) and potion's `InstallWorld` port, the secret store's port and its macOS adapter, the typed channel ([`ampoule-channel`](../ampoule-channel/README.md)) ([`ampoule-keychain`](../ampoule-keychain/README.md)), and the VM sandbox's adapters. Nothing in ampoule depends on it but the command.

## Interface

| Item | What it does |
|---|---|
| `system_store()` | This system's secret store: the macOS Keychain under the service `ampoule`; on Linux and Windows, whose adapters are not built yet, a store that refuses every call with `secret_store_unsupported`, so nothing falls back to a file |
| `Secrets::new(locations, store)`, `Secrets::here()` | A workspace's secrets and the user's receipt key in a store. `write(project, name, value)` keeps a secret in place of its value and says whether one was replaced; the name and value are checked by the sandbox's rule first. `delete(project, name)`, `read(&workspace, name)`. `receipt_key()` reads or makes the key once, then keeps it in memory; `find_receipt_key()` makes nothing |
| `Vm::new(secrets, runner, interrupted)`, `Vm::here(interrupted)` | The VM sandbox on this machine: ampoule's locations and secret store, the runner, and the flag that stops a command. `here` takes this system's store, and finds the runner, `ampoule-belljar-runner` signed with the hypervisor entitlement, beside the running program ([ADR kk9u](../../docs/adr/2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)) |
| `Vm::with_install_world(world)` | The install world potion's installers build a pack in the first time ([`ampoule-install`](../ampoule-install/README.md)'s, for the command). Without one, a pack this machine does not keep is `toolchain_no_install_world` |
| `Vm::workspace_policy(dir)` | The workspace's policy file for a project, for `ampoule_policy::Source::find` |
| `Vm::packs(file)` | The packs the policy names, read before anything is built, so a pack that cannot be named is refused first |
| `Vm::ensure_packs(refs, source, progress)` | Each pack ready on this machine: kept, or built in the install world and locked beside a policy that is a file |
| `Vm::prepare(dir, file, source, progress)` | A system without a belljar platform is `sandbox_unsupported`, and a missing runner `sandbox_unavailable`, before anything is made. Then the workspace of `dir` (which must exist: making one is the caller's), the policy checked with its secrets read from the store (a store that refuses is its own error, not a policy that is not valid), the world's root: potion's userland pack, kept or built by the install world and locked in `root.lock` (`ROOT_LOCK`) in the packs' folder; the receipt key found, the packs made ready last. Gives a `Prepared`. `progress` gets each `Event::Pack` as a line |
| `Prepared::request`, `add_read_only`, `add_socket`, `add_channel` | The request; a read-only grant or a host socket that the caller adds and no person writes in a policy, checked when the session opens. `add_channel(&listener, port)` grants a channel's socket ([ADR 34ff](../../docs/adr/2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md)) |
| `Prepared::place_layer_in(dir)` | Makes the session's layer, what the command writes, in `dir` in place of the workspace's copies folder, so the writes land on `dir`'s file system and tell names apart exactly when it does ([ADR 34ff](../../docs/adr/2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md)). The world shows it as an overlay |
| `Prepared::use_terminal`, `keep_copy` | The two needs the request cannot show by itself: a command on a terminal, and a copy kept at the end |
| `channel` | [`ampoule-channel`](../ampoule-channel/README.md), re-exported: the typed channel to a program in the guest |
| `Vm::with_install_root()` | potion's install world's sandbox: a world roots in the kept userland pack, or potion's bootstrap root when none is kept, written once in the system's temporary folder and removed with the sandbox; it never builds a pack. A bootstrap that cannot be written is `sandbox_unavailable` |
| `Vm::with_bootstrap_fetch(fetch)` | The bootstrap root's packages fetched through `fetch` in place of the download adapter, each still checked against its pin |
| `Vm::open(prepared)`, `Vm::open_kept(id, prepared)` | Holds the workspace, composes the adapters, opens a sandbox session (on a kept copy, as it was left), and waits for the packs' check. Gives a `VmSession` |
| `VmSession::session`, `changes`, `finish` | The core's session, a handle to its copy, and its run, whose receipt says where the policy came from |
| `propose_policy(project)`, `init_policy(path, project)` | A workspace's first policy: its `Proposal`, the packs it would name and the registry and git hosts, git token and Cargo path dependency folders it would propose, then the file written, with the hosts, token and folders commented out and nothing locked (a pack is locked when it is first built); `policy_exists` when a file is there, which is never changed |
| `Vm::kept()` | The store of kept copies |
| `Seeds`, `SeedInfo`, `MadeSeed`, `Vm::seeds(dir)` | A workspace's store of seeds, in `seeds` of ampoule's folder of the workspace (owner only): `<digest>.img`, a carboy image named by its SHA-256 and written in one step with mode 0600, and `<digest>.toml` beside it (`label`, `path`, `made`). `make` writes an image of a folder (or only the paths `--only` names under it, listing the others as `missing`), `list`, `image` (its file, or `seed_not_found`), `delete` |
| `Vm::make_seed(id, path, only, label)` | A seed of the folder `path` of a kept copy's upper folder, as its guest left it, kept in the store of the copy's project's workspace. The copy is held while it is read (`kept_copy_busy` while a session holds it); a copy with no layer is `policy_invalid`, one with no folder of its own at `path` `seed_source_missing` |
| `Prepared::add_seed(path, digest)` | A seed the session shows at `path`, from the workspace's store. `Vm::open` finds its image (`seed_not_found`), checks its SHA-256 (`seed_changed`), and the core checks the path (`seed_path_shown`), before a world starts |
| `Vm::receipt_json(&receipt)`, `Vm::sign(receipt)` | A run's receipt as JSON, its boundary log sealed with this user's key, and its signature with the same key |
| `VmError` | `Sandbox`, `Data`, `Toolchain`, `Receipt`, `Secrets`; `code()` gives the code `ampoule schema` lists. It names no flag and no command |

## Example

```rust
use std::sync::Arc;
use ampoule_policy::Source;
use ampoule_sandbox::GuestCommand;

let vm = ampoule_vm::Vm::here(Arc::default())?;
let source = Source::find(None, false, vm.workspace_policy(project).as_deref());
let file = ampoule_policy::default_file(4);
let prepared = vm.prepare(project, file, &source, &|_| {})?;
let mut session = vm.open(prepared)?;
session.session().exec(GuestCommand::new(["make", "test"]))?;
let mut run = session.finish()?;
run.apply()?;
```

`tests/root.rs` checks the world's root and the runner: a system without a belljar platform is `sandbox_unsupported`, a missing runner `sandbox_unavailable` naming it, and with no userland pack there is no root, while an install root writes potion's bootstrap.

`tests/secrets.rs` checks `Secrets` with the fake store: a secret written, replaced, read and deleted under its workspace's account; a name or value the sandbox would refuse never reaches the store; a store that refuses or is not there keeps its code, also when `prepare` reads a policy's secret.

The real-VM consumer test in [`ampoule-consumer`](../ampoule-consumer/README.md) runs this path.

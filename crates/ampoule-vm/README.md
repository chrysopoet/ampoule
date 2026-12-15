# ampoule-vm

The VM sandbox composed for a caller ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): the command calls it, and so does another product, so both run the same composition. It decides nothing the core decides; it puts the adapters together and orders the work. Unix only, as the VM sandbox is; elsewhere it has only `VmError`, `Secrets` and `system_store`.

It depends on the core ([`ampoule-sandbox`](../ampoule-sandbox/README.md)), the policy, the locations, the receipt, the toolchain packs ([`ampoule-potion`](../ampoule-potion/README.md)) and potion's `InstallWorld` port, the secret store's port and its macOS adapter, the typed channel ([`ampoule-channel`](../ampoule-channel/README.md)) ([`ampoule-keychain`](../ampoule-keychain/README.md)), and the VM sandbox's adapters. Nothing in ampoule depends on it but the command.

## Interface

| Item | What it does |
|---|---|
| `system_store()` | This system's secret store: the macOS Keychain under the service `ampoule`; on Linux and Windows, whose adapters are not built yet, a store that refuses every call with `secret_store_unsupported`, so nothing falls back to a file |
| `Secrets::new(locations, store)`, `Secrets::here()` | A workspace's secrets and the user's receipt key in a store. `write(project, name, value)` keeps a secret in place of its value and says whether one was replaced; the name and value are checked by the sandbox's rule first. `delete(project, name)`, `read(&workspace, name)`. `receipt_key()` reads or makes the key once, then keeps it in memory; `find_receipt_key()` makes nothing |
| `Vm::new(secrets, runner, interrupted)`, `Vm::here(interrupted)` | The VM sandbox on this machine: ampoule's locations and secret store, the runner, and the flag that stops a command. `here` takes this system's store, and finds both tiers' runners beside the running program |
| `Vm::with_belljar_runner(runner)` | The belljar tier's runner, `ampoule-belljar-runner` signed with the hypervisor entitlement ([ADR kk9u](../../docs/adr/2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)). The tier is offered to the core's choice on macOS on Apple silicon while the file is there (elsewhere the tier named is `sandbox_unsupported`), with a copy of the project of its own in the copies folder; a request that names the tier without it is `sandbox_unavailable`, naming the file |
| `Vm::with_install_world(world)` | The install world potion's installers build a pack in the first time ([`ampoule-install`](../ampoule-install/README.md)'s, for the command). Without one, a pack this machine does not keep is `toolchain_no_install_world` |
| `Vm::workspace_policy(dir)` | The workspace's policy file for a project, for `ampoule_policy::Source::find` |
| `Vm::packs(file)` | The packs the policy names, read before anything is built, so a pack that cannot be named is refused first |
| `Vm::ensure_packs(refs, source, progress)` | Each pack ready on this machine: kept, or built in the install world and locked beside a policy that is a file |
| `Vm::prepare(dir, file, source, tier, progress)` | The workspace of `dir` (which must exist: making one is the caller's), the policy checked with its secrets read from the store (a store that refuses is its own error, not a policy that is not valid), the session's `TierChoice`, the world's root: where the belljar tier may be taken, potion's userland pack, kept or built by the install world and locked in `root.lock` (`ROOT_LOCK`) in the packs' folder, else (or when it cannot be made) the base image, fetched when missing;  the receipt key found, the packs made ready last. The microVM's runner is looked for by `open`, and only when the core takes the microVM. Gives a `Prepared`. `progress` gets each `Event` (`Image`, `Pack`) as a line |
| `Prepared::request`, `add_read_only`, `add_socket`, `add_channel` | The request; a read-only grant or a host socket that the caller adds and no person writes in a policy, checked when the session opens. `add_channel(&listener, port)` grants a channel's socket ([ADR 34ff](../../docs/adr/2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md)) |
| `Prepared::place_layer_in(dir)` | Makes the session's layer, what the command writes, in `dir` in place of the workspace's copies folder, so the writes land on `dir`'s file system and tell names apart exactly when it does ([ADR 34ff](../../docs/adr/2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md)). A layer is the microVM's, so the session runs there |
| `Prepared::use_terminal`, `keep_copy` | The two needs the request cannot show by itself: a command on a terminal, and a copy kept at the end, which only the microVM gives |
| `channel` | [`ampoule-channel`](../ampoule-channel/README.md), re-exported: the typed channel to a program in the guest |
| `Vm::with_install_root()` | potion's install world's sandbox: on the belljar tier a world roots in the kept userland pack, or potion's bootstrap root when none is kept, written once in the system's temporary folder and removed with the sandbox; it never builds a pack. A bootstrap that cannot be written is `sandbox_unavailable` |
| `Vm::with_bootstrap_fetch(fetch)` | The bootstrap root's packages fetched through `fetch` in place of the download adapter, each still checked against its pin |
| `Vm::open(prepared)`, `Vm::open_kept(id, prepared)` | Fetches the base image if the core takes the microVM and it is missing, holds the workspace, composes the adapters, opens a sandbox session (on a kept copy, as it was left), and waits for the packs' check. Gives a `VmSession` |
| `VmSession::session`, `changes`, `finish` | The core's session, a handle to its copy, and its run, whose receipt says where the policy came from |
| `propose_policy(project)`, `init_policy(path, project)` | A workspace's first policy: its `Proposal`, the packs it would name and the registry and git hosts and git token it would propose, then the file written, with the hosts and token commented out and nothing locked (a pack is locked when it is first built); `policy_exists` when a file is there, which is never changed |
| `Vm::kept()` | The store of kept copies |
| `Vm::receipt_json(&receipt)`, `Vm::sign(receipt)` | A run's receipt as JSON, its boundary log sealed with this user's key, and its signature with the same key |
| `VmError` | `Sandbox`, `Data`, `Toolchain`, `Receipt`, `Secrets`; `code()` gives the code `ampoule schema` lists. It names no flag and no command |

## Example

```rust
use std::sync::Arc;
use ampoule_policy::Source;
use ampoule_sandbox::GuestCommand;

let vm = ampoule_vm::Vm::here(Arc::default())?;
let source = Source::find(None, false, vm.workspace_policy(project).as_deref());
let file = ampoule_policy::default_file(std::env::consts::ARCH, 4)?;
let prepared = vm.prepare(project, file, &source, ampoule_sandbox::TierChoice::Auto, &|_| {})?;
let mut session = vm.open(prepared)?;
session.session().exec(GuestCommand::new(["make", "test"]))?;
let mut run = session.finish()?;
run.apply()?;
```

`tests/secrets.rs` checks `Secrets` with the fake store: a secret written, replaced, read and deleted under its workspace's account; a name or value the sandbox would refuse never reaches the store; a store that refuses or is not there keeps its code, also when `prepare` reads a policy's secret.

The real-VM consumer test in [`ampoule-consumer`](../ampoule-consumer/README.md) runs this path.

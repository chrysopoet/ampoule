# ampoule-vm

The VM sandbox composed for a caller ([ADR 0049](../../docs/adr/0049-the-vm-sandbox-composed-by-a-library.md)): the command calls it, and so does another product, so both run the same composition. It decides nothing the core decides; it puts the adapters together and orders the work. Unix only, as the VM sandbox is; elsewhere it has only `VmError`, `Secrets` and `system_store`.

It depends on the core ([`ampoule-sandbox`](../ampoule-sandbox/README.md)), the policy, the locations, the receipt, the toolchain store, the secret store's port and its macOS adapter, the typed channel ([`ampoule-channel`](../ampoule-channel/README.md)) ([`ampoule-keychain`](../ampoule-keychain/README.md)), and the VM sandbox's adapters. Nothing in ampoule depends on it but the command.

## Interface

| Item | What it does |
|---|---|
| `system_store()` | This system's secret store ([ADR 0066](../../docs/adr/0066-secrets-and-the-receipt-key-in-the-keychain.md)): the macOS Keychain under the service `ampoule`; on Linux and Windows, whose adapters are not built yet, a store that refuses every call with `secret_store_unsupported`, so nothing falls back to a file |
| `Secrets::new(locations, store)`, `Secrets::here()` | A workspace's secrets and the user's receipt key in a store. `write(project, name, value)` keeps a secret in place of its value and says whether one was replaced; the name and value are checked by the sandbox's rule first. `delete(project, name)`, `read(&workspace, name)`. `receipt_key()` reads or makes the key once, then keeps it in memory; `find_receipt_key()` makes nothing |
| `Vm::new(secrets, runner, interrupted)`, `Vm::here(interrupted)` | The VM sandbox on this machine: ampoule's locations and secret store, the runner, and the flag that stops a command. `here` takes this system's store, and finds the runner beside the running program |
| `Vm::workspace_policy(dir)` | The workspace's policy file for a project, for `ampoule_policy::Source::find` ([ADR 0048](../../docs/adr/0048-a-policy-for-each-workspace.md)) |
| `Vm::packs(file, source)` | The catalog's packs for the policy, with its lock; nothing fetched, so an unknown pack is refused first |
| `Vm::prepare(dir, file, source, progress)` | The workspace of `dir` (which must exist: making one is the caller's), the policy checked with its secrets read from the store (a store that refuses is its own error, not a policy that is not valid), the base image fetched when missing, the runner and the receipt key found, the packs fetched last. Gives a `Prepared`. `progress` gets each `Event` (`Image`, `Pack`) as a line |
| `Prepared::request`, `add_read_only`, `add_socket`, `add_channel` | The request; a read-only grant or a host socket that the caller adds and no person writes in a policy, checked when the session opens. `add_channel(&listener, port)` grants a channel's socket ([ADR 0068](../../docs/adr/0068-a-typed-channel-over-a-host-socket.md)) |
| `channel` | [`ampoule-channel`](../ampoule-channel/README.md), re-exported: the typed channel to a program in the guest |
| `Vm::open(prepared)`, `Vm::open_kept(id, prepared)` | Holds the workspace, composes the adapters, opens a sandbox session (on a kept copy, as it was left, ADR 0055), and waits for the packs' check. Gives a `VmSession` |
| `VmSession::session`, `changes`, `finish` | The core's session, a handle to its copy, and its run, whose receipt says where the policy came from |
| `propose_policy(project)`, `init_policy(path, project)` | A workspace's first policy ([ADR 0051](../../docs/adr/0051-a-workspace-policy-from-the-projects-toolchains.md), [ADR 0067](../../docs/adr/0067-the-first-policy-proposes-registry-and-git-hosts.md)): its `Proposal`, the packs it would name and the registry and git hosts and git token it would propose, then the file written with the packs locked beside it, offline, and the hosts and token commented out; `policy_exists` when a file is there, which is never changed |
| `Vm::kept()` | The store of kept copies ([ADR 0046](../../docs/adr/0046-a-kept-copy-applied-and-reverted-many-times.md)) |
| `Vm::sign(receipt)` | A receipt's signature with this user's key |
| `VmError` | `Sandbox`, `Data`, `Toolchain`, `Receipt`, `Secrets`; `code()` gives the code `ampoule schema` lists. It names no flag and no command |

## Example

```rust
use std::sync::Arc;
use ampoule_policy::Source;
use ampoule_sandbox::GuestCommand;

let vm = ampoule_vm::Vm::here(Arc::default())?;
let source = Source::find(None, false, vm.workspace_policy(project).as_deref());
let file = ampoule_policy::default_file(std::env::consts::ARCH, 4)?;
let prepared = vm.prepare(project, file, &source, &|_| {})?;
let mut session = vm.open(prepared)?;
session.session().exec(GuestCommand::new(["make", "test"]))?;
let mut run = session.finish()?;
run.apply()?;
```

`tests/secrets.rs` checks `Secrets` with the fake store: a secret written, replaced, read and deleted under its workspace's account; a name or value the sandbox would refuse never reaches the store; a store that refuses or is not there keeps its code, also when `prepare` reads a policy's secret.

The real-VM consumer test in [`ampoule-consumer`](../ampoule-consumer/README.md) runs this path.

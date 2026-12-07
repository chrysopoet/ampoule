# ampoule-vm

The VM sandbox composed for a caller ([ADR 0056](../../docs/adr/0056-the-vm-sandbox-composed-by-a-library.md)): the command calls it, and so does another product, so both run the same composition. It decides nothing the core decides; it puts the adapters together and orders the work. Unix only, as the VM sandbox is; elsewhere it has only `VmError`.

It depends on the core ([`ampoule-sandbox`](../ampoule-sandbox/README.md)), the policy, the locations, the receipt, the toolchain store, and the VM sandbox's adapters. Nothing in ampoule depends on it but the command.

## Interface

| Item | What it does |
|---|---|
| `Vm::new(locations, runner, interrupted)`, `Vm::here(interrupted)` | The VM sandbox on this machine: ampoule's locations, the runner, and the flag that stops a command. `here` finds the runner beside the running program |
| `Vm::workspace_policy(dir)` | The workspace's policy file for a project, for `ampoule_policy::Source::find` ([ADR 0055](../../docs/adr/0055-a-policy-for-each-workspace.md)) |
| `Vm::packs(file, source)` | The catalog's packs for the policy, with its lock; nothing fetched, so an unknown pack is refused first |
| `Vm::prepare(dir, file, source, progress)` | The workspace of `dir` (which must exist: making one is the caller's), the policy checked with its secrets, the base image fetched when missing, the runner and the receipt key found, the packs fetched last. Gives a `Prepared`. `progress` gets each `Event` (`Image`, `Pack`) as a line |
| `Prepared::request`, `add_read_only`, `add_socket` | The request; a read-only grant or a host socket that the caller adds and no person writes in a policy, checked when the session opens |
| `Vm::open(prepared)`, `Vm::open_kept(id, prepared, sync)` | Holds the workspace, composes the adapters, opens a sandbox session (on a kept copy, a fork's source set to its parent), and waits for the packs' check. Gives a `VmSession` |
| `VmSession::session`, `changes`, `finish` | The core's session, a handle to its copy, and its run, whose receipt says where the policy came from |
| `propose_policy(project)`, `init_policy(path, project)` | A workspace's first policy ([ADR 0059](../../docs/adr/0059-a-workspace-policy-from-the-projects-toolchains.md)): the packs it would name, then the file written with them and locked beside it, offline; `policy_exists` when a file is there, which is never changed |
| `Vm::kept()` | The store of kept copies ([ADR 0053](../../docs/adr/0053-a-kept-copy-applied-and-reverted-many-times.md)) |
| `Vm::sign(receipt)` | A receipt's signature with this user's key |
| `VmError` | `Sandbox`, `Data`, `Toolchain`, `Receipt`; `code()` gives the code `ampoule schema` lists. It names no flag and no command |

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

The real-VM consumer test in [`ampoule-consumer`](../ampoule-consumer/README.md) runs this path.

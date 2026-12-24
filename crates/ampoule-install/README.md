# ampoule-install

The install world of potion on ampoule's VM sandbox (ADR 34ff). It implements potion's `InstallWorld`: one VM session runs a plan's program, with the network limited to the plan's hosts, and the changes of an exit-0 run are applied to the folder the caller gives. The session is a belljar world whose root is the userland pack this machine keeps, or, with none kept, potion's bootstrap root, the userland's pinned packages unpacked on the host, written once for the world and removed with it (`Vm::with_install_root`; [ADR kk9u](../../docs/adr/2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)). A program that makes a system call belljar does not answer fails as the install's own error. A system without a belljar platform has no install world (`Unavailable`).

**Depends on:** `ampoule-data`, `ampoule-policy`, `ampoule-sandbox`, `ampoule-vm`, and potion's core crate. **Must not depend on:** the command, or any other adapter.

## Interface

| Item | Use |
|---|---|
| `VmInstallWorld::new(vm, timeout)` | The world over a composed `Vm`, stopping each plan at `timeout` |
| `VmInstallWorld::here(timeout)` | The world on this machine, with the runner found beside the running program |
| `policy_for(plan)` | The policy a plan runs under: the default one, whose `hosts` are the plan's hosts, each one exact name, and nothing else. A pattern or anything that is not a host name is `Unavailable` |

The folder is made a workspace for the run when it is in none, and that workspace is deleted as the install ends, failed or not, so an install leaves none behind. A folder already in a workspace keeps it.

What the program writes is kept beside the folder, on its file system, in a hidden folder for the owner only that is removed as the install ends, so the world tells apart names that differ only in case exactly when the folder does. On macOS, give a folder on a case-sensitive volume (a sparse disk image of one costs no space until written) for a pack whose names differ only in case, such as potion's userland and Python packs. The folder's parent must be writable.

Errors map from data, never from text: a refused request is `Refused`, a time limit is `TimedOut`, an exit code or a signal is `Failed`, with the end of the program's standard error, and anything else is `Unavailable`. Unix only, as the VM sandbox is.

## Tests

- `tests/network.rs`, no VM: the policy of each of potion's plans (userland, Rust, Node, Go, Python) allows that plan's hosts, and refuses the other plans' hosts, a host under one of its own and any other; a pattern or a name that is not a host is `Unavailable`.
- `tests/install.rs`: two tests run without a VM: another architecture is `Unavailable`, and an install that cannot start (no runner, on a home of the test's own) leaves no workspace. Seven tests need the real VM and no network, and are `#[ignore]`d, in the local 5-minute group: changes come back, a refused host is refused, the time limit applies, a failing exit applies nothing, a failing program's standard error reaches the caller, an install leaves no workspace whether it passes or fails, and on macOS names that differ only in case come back from a folder on a case-sensitive volume. One more mounts a disk image and needs no VM: the root of a case-sensitive volume, whose neighbour ignores case, is `Unavailable`. They need the release runner (`cargo build --release -p ampoule-belljar`). Run them with `cargo test -p ampoule-install -- --ignored --skip potions_userland --skip packs_install`. On macOS, in the 1-hour group, since they need the network: potion's userland and Python packs install with every name (`cargo test -p ampoule-install potions_userland -- --ignored`), and Rust's, Node's and Go's packs install (`cargo test -p ampoule-install rusts_nodes_and_gos_packs_install -- --ignored`).

## Example

`measurements/installation/install.rs` runs potion's `potion-rust` installer as a first install or from a store. The runner is the workspace's `ampoule-belljar-runner`, built by the same command and signed with `crates/ampoule-belljar/hypervisor.entitlements`:

```sh
cargo build --release --workspace --examples
target/release/examples/install first [--store DIR]
target/release/examples/install cached --store DIR --digest HEX
```

It prints one JSON line (`wall_ms`, `digest`, `passed`) and exits 1 when not passed.

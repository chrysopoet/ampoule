# ampoule-install

The install world of potion on ampoule's VM sandbox (ADR 34ff). It implements potion's `InstallWorld`: one VM session runs a plan's program, with the network limited to the plan's hosts, and the changes of an exit-0 run are applied to the folder the caller gives.

**Depends on:** `ampoule-data`, `ampoule-policy`, `ampoule-sandbox`, `ampoule-vm`, and potion's core crate. **Must not depend on:** the command, or any other adapter.

## Interface

| Item | Use |
|---|---|
| `VmInstallWorld::new(vm, timeout)` | The world over a composed `Vm`, stopping each plan at `timeout` |
| `VmInstallWorld::here(timeout)` | The world on this machine, with the runner found beside the running program |
| `policy_for(plan)` | The policy a plan runs under: the default one, whose `hosts` are the plan's hosts, each one exact name, and nothing else. A pattern or anything that is not a host name is `Unavailable` |

The folder is made a workspace for the run when it is in none, and that workspace is deleted as the install ends, failed or not, so an install leaves none behind. A folder already in a workspace keeps it.

Errors map from data, never from text: a refused request is `Refused`, a time limit is `TimedOut`, an exit code or a signal is `Failed`, and anything else is `Unavailable`. Unix only, as the VM sandbox is.

## Tests

- `tests/network.rs`, no VM: the policy of each of potion's plans (userland, Rust, Node, Go, Python) allows that plan's hosts, and refuses the other plans' hosts, a host under one of its own and any other; a pattern or a name that is not a host is `Unavailable`.
- `tests/install.rs`: two tests run without a VM: another architecture is `Unavailable`, and an install that cannot start (no runner, on a home of the test's own) leaves no workspace. Five tests need the real VM and are `#[ignore]`d: changes come back, a refused host is refused, the time limit applies, a failing exit applies nothing, and an install leaves no workspace whether it passes or fails. Run them with `cargo test -p ampoule-install -- --ignored`.

## Example

`examples/install.rs` runs potion's `potion-rust` installer as a first install or from a store. The runner is the workspace's `ampoule-krun-runner`, built by the same command:

```sh
cargo build --release --workspace --examples
target/release/examples/install first [--store DIR]
target/release/examples/install cached --store DIR --digest HEX
```

It prints one JSON line (`wall_ms`, `digest`, `passed`) and exits 1 when not passed.

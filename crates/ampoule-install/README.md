# ampoule-install

The install world of potion on ampoule's VM sandbox (ADR 0009). It implements potion's `InstallWorld`: one VM session runs a plan's program, with the network limited to the plan's hosts, and the changes of an exit-0 run are applied to the folder the caller gives.

**Depends on:** `ampoule-policy`, `ampoule-sandbox`, `ampoule-vm`, and potion's core crate. **Must not depend on:** the command, or any other adapter.

## Interface

| Item | Use |
|---|---|
| `VmInstallWorld::new(vm, timeout)` | The world over a composed `Vm`, stopping each plan at `timeout` |
| `VmInstallWorld::here(timeout)` | The world on this machine, with the runner found beside the running program |

Errors map from data, never from text: a refused request is `Refused`, a time limit is `TimedOut`, an exit code or a signal is `Failed`, and anything else is `Unavailable`. Unix only, as the VM sandbox is.

## Tests

- `tests/install.rs`: one test runs without a VM (another architecture is `Unavailable`). Four tests need the real VM and are `#[ignore]`d: changes come back, a refused host is refused, the time limit applies, and a failing exit applies nothing. Run them with `cargo test -p ampoule-install -- --ignored`.

## Example

`examples/install.rs` runs potion's `potion-rust` installer as a first install or from a store. The runner is the workspace's `ampoule-krun-runner`, built by the same command:

```sh
cargo build --release --workspace --examples
target/release/examples/install first [--store DIR]
target/release/examples/install cached --store DIR --digest HEX
```

It prints one JSON line (`wall_ms`, `digest`, `passed`) and exits 1 when not passed.

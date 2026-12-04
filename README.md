# ampoule

Sandbox. A sealed vessel: what runs inside stays inside. Today it is the supervisor the sandbox is built on: it runs a program, stops it and everything it started at a time limit, and reports how it ended, how long it took and its peak memory. The sandbox comes next.

Part of the [chrysopoet](https://github.com/chrysopoet) family. Stage: incubating ([ADR 0001](docs/adr/0001-ampoule-product.md)).

## Golden path

```sh
ampoule run --timeout 10s -- sh -c 'echo hello'        # its output, then the report on standard error
ampoule run --json --timeout 1s -- sleep 5             # stopped at its limit: "timed_out": true
```

`ampoule schema` prints the shape of every `--json` output and every error code. Another product uses the libraries, not the command: see [`ampoule-consumer`](crates/ampoule-consumer/README.md).

## Parts

| Component | Is |
|---|---|
| [`ampoule`](crates/ampoule/README.md) | The core: what to run, the `Program` port, waiting until a service is ready, the errors |
| [`ampoule-process`](crates/ampoule-process/README.md) | The adapter that starts, watches and stops programs on this machine |
| [`ampoule-cli`](crates/ampoule-cli/README.md) | The `ampoule` command |
| [`ampoule-testkit`](crates/ampoule-testkit/README.md) | A fake program that fails on demand, and the contract every `Program` passes |
| [`ampoule-consumer`](crates/ampoule-consumer/README.md) | A test of using ampoule as another product would |

## Decisions

The design is recorded in [`docs/adr/`](docs/adr/). Start with [ADR 0001](docs/adr/0001-ampoule-product.md).

## Build and test

```sh
cargo install --path crates/ampoule-cli    # puts `ampoule` on your PATH
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

Every test needs only the machine, and none needs a model or the internet.

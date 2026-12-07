# ampoule

Sandbox. A sealed vessel: what runs inside stays inside, in one of two sandboxes. The VM sandbox, `ampoule vm run`, runs a command in a Linux microVM over a copy of a project, reaching only the folders and hosts its policy grants, and returns what the command changed and a signed receipt of what it was allowed and did. The native sandbox, `ampoule native run`, runs the machine's own program under the system's own sandbox (the App Sandbox on macOS, Landlock on Linux), reading only its own files, with the GPU when it is granted. Beneath both is a supervisor that other products use alone: it runs a program, stops it and everything it started at a time limit, and reports how it ended, how long it took and its peak memory.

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
| [`ampoule-sandbox`](crates/ampoule-sandbox/README.md) | The core of the sandbox: workspace ports, the rules that find what a run changed, the errors |
| [`ampoule-clone`](crates/ampoule-clone/README.md) | The adapter that copies a folder, cloning where it can, and reads what changed |
| [`ampoule-wire`](crates/ampoule-wire/README.md) | The messages between the host and the agent in a guest, and their encoding |
| [`ampoule-agent`](crates/ampoule-agent/README.md) | The first process of a guest: runs the commands the host sends and returns their output |
| [`image`](image/README.md) | The guest image: a pinned, reproducible build of the root folder a sandbox boots |
| [`ampoule-image`](crates/ampoule-image/README.md) | The digest of an image folder, which a run checks before and after it clones the image, with a stamp so an unchanged image is not hashed again |
| [`ampoule-krun`](crates/ampoule-krun/README.md) | The adapter that boots a libkrun microVM and drives its agent |
| [`ampoule-relay`](crates/ampoule-relay/README.md) | The relay: carries a guest's HTTP requests to the hosts its rules allow, and refuses the others |
| [`ampoule-policy`](crates/ampoule-policy/README.md) | The sandbox policy file, in TOML: read, checked, and described by its schema |
| [`ampoule-data`](crates/ampoule-data/README.md) | Where ampoule keeps its files: a project's copies and secrets, and the guest image |
| [`ampoule-appsandbox`](crates/ampoule-appsandbox/README.md) | The native sandbox on macOS: a pool of App Sandbox helpers that ampoule makes, signs and reuses |
| [`ampoule-landlock`](crates/ampoule-landlock/README.md) | The native sandbox on Linux: Landlock and seccomp, in a helper that becomes the program |
| [`ampoule-toolchain`](crates/ampoule-toolchain/README.md) | Toolchain packs: the catalog, a checked download, safe unpacking, and the store of packs, each a read-only disk image that a guest mounts |
| [`ampoule-download`](crates/ampoule-download/README.md) | The download adapter: fetches a file over HTTPS |
| [`ampoule-erofs`](crates/ampoule-erofs/README.md) | The disk image adapter: writes a folder as a read-only erofs image, the same bytes for the same folder |
| [`ampoule-walk`](crates/ampoule-walk/README.md) | Walks a folder tree with one thread per processor |
| [`ampoule-vm`](crates/ampoule-vm/README.md) | The VM sandbox composed for a caller: the policy found, the image and the packs fetched, the adapters put together |
| [`ampoule-receipt`](crates/ampoule-receipt/README.md) | A run's receipt as JSON, its canonical bytes, and its signature with Ed25519 and ML-DSA-65 together |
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

# ampoule

Sandbox. A sealed vessel: what runs inside stays inside, in one of two sandboxes. The VM sandbox, `ampoule vm run`, runs a command in a Linux microVM over a project's folder, with its writes kept in a layer apart, reaching only the folders and hosts its policy grants, and returns what the command changed and a signed receipt of what it was allowed and did. The native sandbox, `ampoule native run`, runs the machine's own program under the system's own sandbox (the App Sandbox on macOS, Landlock on Linux), reading only its own files, with the GPU when it is granted. Both start, watch and stop their programs through [sequester](https://github.com/chrysopoet/sequester), the supervisor, another product.

Part of the [chrysopoet](https://github.com/chrysopoet) family. Stage: incubating ([ADR 0001](docs/adr/0001-ampoule-product.md)).

## Golden path

From a project's folder, on a Mac with libkrun:

```sh
ampoule policy init --workspace . --init                                   # the project's policy: its folder alone, no host
ampoule vm run --workspace . -- sh -c 'echo hello; echo note > note.txt'   # in a microVM over the folder: "changes: 1 added", not applied
```

`ampoule schema` prints the shape of every `--json` output and every error code. Another product uses the libraries, not the command: see [`ampoule-consumer`](crates/ampoule-consumer/README.md).

## Parts

| Component | Is |
|---|---|
| [`ampoule-sandbox`](crates/ampoule-sandbox/README.md) | The core of the sandbox: workspace ports, the rules that find what a run changed, the errors |
| [`ampoule-clone`](crates/ampoule-clone/README.md) | The adapter that gives a folder as a layer, or copies it, and reads what changed |
| [`ampoule-wire`](crates/ampoule-wire/README.md) | The messages between the host and the agent in a guest, and their encoding |
| [`ampoule-channel`](crates/ampoule-channel/README.md) | A typed channel between a program on the host and one in a guest, over a granted host socket |
| [`ampoule-agent`](crates/ampoule-agent/README.md) | The first process of a guest: runs the commands the host sends and returns their output |
| [`image`](image/README.md) | The guest image: a pinned, reproducible build of the root folder a sandbox boots |
| [`ampoule-image`](crates/ampoule-image/README.md) | The digest of an image folder, which a run checks before and after it clones the image, with a stamp so an unchanged image is not hashed again |
| [`ampoule-krun`](crates/ampoule-krun/README.md) | The adapter that boots a libkrun microVM and drives its agent |
| [`ampoule-relay`](crates/ampoule-relay/README.md) | The `Egress` adapter: a guest's network through [spile](https://github.com/chrysopoet/spile)'s relay, and the links to the host's ports and sockets |
| [`ampoule-policy`](crates/ampoule-policy/README.md) | The sandbox policy file, in TOML: read, checked, and described by its schema |
| [`ampoule-data`](crates/ampoule-data/README.md) | Where ampoule keeps its files: a project's copies, the guest image, and the accounts of its secrets in the secret store |
| [`ampoule-secrets`](crates/ampoule-secrets/README.md) | The secret store's port: where the values of secrets and the receipt key are kept |
| [`ampoule-keychain`](crates/ampoule-keychain/README.md) | The secret store's adapter for the macOS Keychain |
| [`ampoule-appsandbox`](crates/ampoule-appsandbox/README.md) | The native sandbox on macOS: a pool of App Sandbox helpers that ampoule makes, signs and reuses |
| [`ampoule-landlock`](crates/ampoule-landlock/README.md) | The native sandbox on Linux: Landlock and seccomp, in a helper that becomes the program |
| [`ampoule-toolchain`](crates/ampoule-toolchain/README.md) | Toolchain packs: the catalog, a checked download, safe unpacking, and the store of packs, each a read-only disk image that a guest mounts |
| [`ampoule-download`](crates/ampoule-download/README.md) | The download adapter: fetches a file over HTTPS |
| [`ampoule-erofs`](crates/ampoule-erofs/README.md) | The disk image adapter: writes a folder as a read-only erofs image, the same bytes for the same folder |
| [`ampoule-walk`](crates/ampoule-walk/README.md) | Walks a folder tree with one thread per processor |
| [`ampoule-vm`](crates/ampoule-vm/README.md) | The VM sandbox composed for a caller: the policy found, the image and the packs fetched, the adapters put together |
| [`ampoule-install`](crates/ampoule-install/README.md) | potion's install world on the VM sandbox: a pack's installer runs in a VM that reaches only its hosts (ADR 0075) |
| [`ampoule-receipt`](crates/ampoule-receipt/README.md) | A run's receipt as JSON, its canonical bytes, and its signature with Ed25519 and ML-DSA-65 together |
| [`ampoule-cli`](crates/ampoule-cli/README.md) | The `ampoule` command |
| [`ampoule-testkit`](crates/ampoule-testkit/README.md) | Fakes of the sandbox's ports that fail on demand, and the contracts every adapter passes |
| [`ampoule-consumer`](crates/ampoule-consumer/README.md) | A test of using ampoule as another product would |

## Decisions

The design is recorded in [`docs/adr/`](docs/adr/). Start with [ADR 0001](docs/adr/0001-ampoule-product.md).

## Build and test

```sh
libkrun/build                              # on macOS: ampoule's pinned libkrun, into ~/.chrysopoet/ampoule/libkrun
cargo install --path crates/ampoule-cli    # puts `ampoule` on your PATH
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

Every test needs only the machine, and none needs a model or the internet.

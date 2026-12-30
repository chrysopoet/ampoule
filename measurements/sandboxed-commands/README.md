# Sandboxed commands

Measurements comparing `ampoule-hook run` against native host execution and verifying signed-receipt reachability and read-only build seeds.

## Inputs and specs

- [`spec.toml`](spec.toml): times trivial, `cargo fetch`, `cargo test --no-run`, and `cargo test` commands under `ampoule-hook run` versus host execution, checking that guest writes return as a clean `git apply`-able patch.
- [`reach-spec.toml`](reach-spec.toml): verifies that a sandboxed run reaches only granted hosts, denies ungranted hosts (`crates.io`), reports the refused host, mounts the read-only build seed, and produces a valid signed receipt.
- [`probe.sh`](probe.sh): driver script invoked by both specs.

## Running and validation

Prepare a target Git repository with an ampoule policy granting the required crate registry hosts, build `ampoule` and `ampoule-hook`, and run from the repository root:

```sh
ledgerbook spec check measurements/sandboxed-commands/spec.toml
AMPOULE_BIN=target/release/ampoule ledgerbook spec run measurements/sandboxed-commands/spec.toml
AMPOULE_BIN=target/release/ampoule ledgerbook spec run measurements/sandboxed-commands/reach-spec.toml
```

Check results with `ledgerbook summary --measurement sandboxed-commands --batch last --require-completed` and `ledgerbook summary --measurement sandbox-reach --batch last --require-completed`.

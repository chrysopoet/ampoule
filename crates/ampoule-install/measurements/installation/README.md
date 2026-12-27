# Installation

Measure installing and preparing packs using the local fixtures described in the driver comments. Verify the resulting tools before comparing times.

From the package root, check the Rust targets with `cargo check --offline --example install --example packs`.

## First userland install

Use the repository root on Apple silicon. Set `TMPDIR` to case-sensitive
scratch and `APK_CACHE` to a directory with the pinned aarch64 files from
Wolfi, named NAME-VERSION.apk. Use the union of PACKAGES and BOOT in
Potion's potion-apk pins. The bootstrap writer verifies each file.
Set `APK_RUNNER` to a scratch copy of the release runner signed with
`crates/ampoule-belljar/hypervisor.entitlements`. Set `APK_DIGEST` to
the independently pinned userland digest in first-userland.toml.

```sh
cargo build --locked --offline --release -p ampoule-install --example first-userland
spec=crates/ampoule-install/measurements/installation/first-userland.toml
ledgerbook spec check "$spec"
ledgerbook spec run "$spec"
ledgerbook summary --measurement ampoule-first-userland --batch last --require-completed
```

Each run gets an empty home and store. The guest has no network grants.
The driver rejects duplicate or missing host reads and an unexpected pack
digest. Host bytes are local archive bytes. Potion's earlier
`potion-first-install` used Docker, network fetches and userland 2026.12.15,
so elapsed times and total network traffic cannot be compared directly.

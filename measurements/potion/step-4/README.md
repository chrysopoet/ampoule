# potion step 4 measurements (ADR n5rb)

The userland pack (`potion-apk`, set `2026.12.10`) installed through ampoule's VM install world, and checked from the store. The command is a one-off program, `prog/`, which depends on ampoule's `ampoule-install` and potion's crates by path. Build it, then run the specs from the organisation repository:

```sh
cargo build --release --manifest-path measurements/potion/step-4/prog/Cargo.toml --target-dir /tmp/potion-step-4/prog/target
ledgerbook spec run measurements/potion/step-4/install.toml
ledgerbook spec run measurements/potion/step-4/cached.toml
```

| Spec | Measurement, group | Measures |
|---|---|---|
| `install.toml` | `potion-step-4-userland`, `first` | Three first installs into new folders, kept in `/tmp/potion-step-4/store`; the digest of each |
| `cached.toml` | `potion-step-4-userland`, `cached` | The pack checked by its digest in that store |

The results are in [ADR n5rb](../../../docs/adr/2026-12-30-084854-ku5f-consolidate-toolchain-packs-into-ampoule-packs-and-pin-wave.md).

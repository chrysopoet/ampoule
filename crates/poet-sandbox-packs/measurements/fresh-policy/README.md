# Fresh policy reuse

Run from the `poet-sandbox` workspace checkout.

```sh
cargo build --locked --offline -p poet-sandbox-packs --example fresh-policy
ledgerbook spec check crates/poet-sandbox-packs/measurements/fresh-policy/spec.toml
ledgerbook spec run crates/poet-sandbox-packs/measurements/fresh-policy/spec.toml
ledgerbook summary --measurement ampoule-fresh-policy --batch last --require-completed
```

Each trial starts with an empty store and two absent policy locks.
The real pack store and disk writer use a fake Node install world.
Require one seed install and zero additional installs for the second
workspace. Both pins and both disk identities must match. These counts
do not measure guest execution, download time or a real Node installation.

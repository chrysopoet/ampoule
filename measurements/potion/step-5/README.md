# potion step 5 measurements (ADR c3wr)

Two checks of potion's Node packs, run from the organisation repository. Both use step 4b's one-off install program (`../step-4b/prog`, with `--kind node`), its Docker install world and its case-sensitive volume.

```sh
ledgerbook spec run measurements/potion/step-5/install.toml
sh measurements/potion/step-5/setup.sh     # once, before the criterion: ledgerbook reads the image's digest first
ledgerbook spec run measurements/potion/step-5/criterion.toml
```

| Spec | Measurement, group | Checks | Claim |
|---|---|---|---|
| `install.toml` | `potion-step-5-node`, `aarch64` | Two first installs of Node 26.14.0 from nodejs.org, each checked against `SHASUMS256.txt`, with one digest | c3wr c5 |
| `criterion.toml` | `potion-step-5-node-criterion`, `aarch64` | In a belljar world whose root is the userland and Node packs alone (`make-root.sh`), `node` runs a script, and `npm --version` and `npx --version` answer npm's version (`criterion.sh`) | c3wr c6 |

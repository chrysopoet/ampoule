# potion step 6 measurements (ADR w5p3)

Two checks of potion's Python packs, run from the organisation repository. Both use step 4b's one-off install program (`../step-4b/prog`, with `--kind python`), its Docker install world and its case-sensitive volume, since a Python pack holds names that differ only in case.

```sh
ledgerbook spec run measurements/potion/step-6/install.toml
sh measurements/potion/step-6/setup.sh     # once, before the criterion: ledgerbook reads the image's digest first
ledgerbook spec run measurements/potion/step-6/criterion.toml
```

| Spec | Measurement, group | Checks | Claim |
|---|---|---|---|
| `install.toml` | `potion-step-6-python`, `aarch64` | Two first installs of Python 3.13.18 from python-build-standalone's oldest release that holds it, each checked against that release's `SHA256SUMS`, with one digest | w5p3 c6 |
| `criterion.toml` | `potion-step-6-python-criterion`, `aarch64` | In a belljar world whose root is the userland and Python packs alone (`make-root.sh`), `python3` runs a script with its C extensions (ctypes, hashlib, math, sqlite3, ssl, zlib), and `pip --version` answers pip's version (`criterion.sh`) | w5p3 c7 |

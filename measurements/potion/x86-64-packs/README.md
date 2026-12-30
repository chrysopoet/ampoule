# potion x86_64 pack installs (ADRs c3wr, w5p3, 7f78)

The Node, Python and Go packs installed for x86_64, run from the organisation repository. It uses step 4b's one-off install program (`../step-4b/prog`), its install world for linux/amd64 (emulated on Apple silicon) and its case-sensitive volume.

```sh
ledgerbook spec run measurements/potion/x86-64-packs/install.toml
```

| Spec | Measurement, group | Checks | Claim |
|---|---|---|---|
| `install.toml` | `potion-x86-64-packs`, `node` | Two installs of Node 26.14.0 for x86_64, with one digest | c3wr c7 |
| `install.toml` | `potion-x86-64-packs`, `python` | Two installs of Python 3.13.18 for x86_64, with one digest | w5p3 c8 |
| `install.toml` | `potion-x86-64-packs`, `go` | Two installs of Go 1.27.4 for x86_64, with one digest | 7f78 c7 |

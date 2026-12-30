# potion step 7 measurements (ADR 7f78)

Two checks of potion's Go packs, run from the organisation repository. The install uses step 4b's one-off install program (`../step-4b/prog`, with `--kind go`) and its Docker install world.

```sh
ledgerbook spec run measurements/potion/step-7/install.toml
sh measurements/potion/step-7/setup.sh     # once, before the criterion: ledgerbook reads the image's digest first
ledgerbook spec run measurements/potion/step-7/criterion.toml
```

| Spec | Measurement, group | Checks | Claim |
|---|---|---|---|
| `install.toml` | `potion-step-7-go`, `aarch64` | Two first installs of Go 1.27.4 from dl.google.com, each checked against its `.sha256`, with one digest | 7f78 c5 |
| `criterion.toml` | `potion-step-7-go-belljar-criterion`, `aarch64` | In a belljar world whose root is the userland and Go packs alone (`make-root.sh`), `go` builds a program with goroutines and `crypto/sha256`, and it runs (`criterion.sh`). Programs linked at `0x10000`, as Go's are, start since belljar ADR x397; run from the organisation repository with a built belljar checkout | 7f78 c6 |

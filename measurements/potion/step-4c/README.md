# potion step 4c measurements (ADR n5rb)

Three checks of potion's userland pack, run from the organisation repository. All use step 4b's install world and its case-sensitive volume; the first two use its one-off install program (`../step-4b/prog`), and `write-tree.toml` writes out the pack that step 4b's install kept.

```sh
ledgerbook spec run measurements/potion/step-4c/criterion.toml
ledgerbook spec run measurements/potion/step-4c/x86-64.toml
ledgerbook spec run measurements/potion/step-4c/write-tree.toml
```

| Spec | Measurement, group | Checks | Claim |
|---|---|---|---|
| `criterion.toml` | `potion-step-4c-criterion`, `aarch64` | In a belljar world whose root is the userland and Rust packs alone (`make-root.sh`), `sh`, `ls` and `git status` run, and a C and a Rust program are built and run (`criterion.sh`) | n5rb c8 |
| `x86-64.toml` | `potion-step-4c-x86-64`, `x86_64` | Two first installs of the x86_64 set in an emulated amd64 container; each passes the plan's set check, with one digest | n5rb c9 |
| `write-tree.toml` | `potion-write-tree`, `case-sensitive` and `default-volume` | potion-store's `write_tree` example writes the kept userland pack out: on the case-sensitive volume with the pack's digest, and on the default volume it is refused as a folder that ignores case | n5rb c13, c14 |

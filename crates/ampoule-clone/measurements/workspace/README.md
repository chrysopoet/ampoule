# Workspace

Measure workspace creation and changeset detection. Use disposable files and compare the reported changes against the known edits.

From the package root, check the Rust targets with `cargo check --offline --example changeset --example workspace`.

From the repository root validate the spec with `ledgerbook spec check crates/ampoule-clone/measurements/workspace/changeset.toml`. Review inputs and limits before running. Keep run data in Ledgerbook.

## Go archive apply

Export `V` as a private case-sensitive APFS scratch volume. Use Potion's
`write_tree` example to extract the verified Go 1.27.4 Linux arm64 pack
to `$V/fixture`. The expected digest is in `apply-go.rs`. Build
`cargo build --release --offline --locked -p ampoule-clone --example apply-go`
at baseline `22eefed` and at the candidate revision. Place the executables at
`$V/before` and `$V/after`. Run the following from the repository root.

```sh
ledgerbook spec check crates/ampoule-clone/measurements/workspace/apply-go.toml
ledgerbook spec run crates/ampoule-clone/measurements/workspace/apply-go.toml
ledgerbook summary --measurement ampoule-apply-go --batch last --require-completed
```

Each invocation clones the archive into an upper folder. The total starts at
the second listing, as in `Run::apply`, and ends after the write. It includes
the preflight recheck. Require exact ordered paths, no refusals and the
original tree digest after applying. The timed interval excludes preparation,
the final digest check and cleanup. The fixture has no guest override attributes.
Separate regression tests cover override modes and concurrent changes.

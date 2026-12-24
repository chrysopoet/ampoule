# Workspace

Measure workspace creation and changeset detection. Use disposable files and compare the reported changes against the known edits.

From the package root, check the Rust targets with `cargo check --offline --example changeset --example workspace`.

From the repository root validate the spec with `ledgerbook spec check crates/ampoule-clone/measurements/workspace/changeset.toml`. Review inputs and limits before running. Keep run data in Ledgerbook.

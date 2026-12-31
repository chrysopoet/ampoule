# Workspace

Measure workspace creation and changeset detection. Use disposable files and compare the reported changes against the known edits.

From the package root, check the Rust targets with `cargo check --offline --example changeset --example workspace`.

From the repository root validate the spec with `ledgerbook spec check crates/poet-sandbox-clone/measurements/workspace/changeset.toml`. Review inputs and limits before running. Keep run data in Ledgerbook.

## Go archive apply

Export `V` as a private case-sensitive APFS scratch volume. Use Potion's
`write_tree` example to extract the verified Go 1.27.4 Linux arm64 pack
to `$V/fixture`. The expected digest is in `apply-go.rs`. Build
`cargo build --release --offline --locked -p poet-sandbox-clone --example apply-go`
at baseline `22eefed` and at the candidate revision. Place the executables at
`$V/before` and `$V/after`. Run the following from the repository root.

```sh
ledgerbook spec check crates/poet-sandbox-clone/measurements/workspace/apply-go.toml
ledgerbook spec run crates/poet-sandbox-clone/measurements/workspace/apply-go.toml
ledgerbook summary --measurement poet-sandbox-apply-go --batch last --require-completed
```

Each invocation clones the archive into an upper folder. The total starts at
the second listing, as in `Run::apply`, and ends after the write. It includes
the preflight recheck. Require exact ordered paths, no refusals and the
original tree digest after applying. The timed interval excludes preparation,
the final digest check and cleanup. The fixture has no guest override attributes.
Separate regression tests cover override modes and concurrent changes.

## Pinned vendored workspace

Export `V` as a new absolute scratch directory on macOS APFS.
From the `poet-sandbox` checkout prepare the input with Cargo 1.100.0.

```sh
mkdir "$V/fixture"
git -C "${POET_VM_ARCHIVE_REPO:?set POET_VM_ARCHIVE_REPO to the pinned archive checkout}" archive 182da39 Cargo.toml Cargo.lock crates | tar -xf - -C "$V/fixture"
(cd "$V/fixture" && cargo vendor --locked --offline vendor >/dev/null)
cargo build --release --locked --offline -p poet-sandbox-clone --example pinned
target/release/examples/pinned identify
```

Identify edits an independent temporary copy. Check both digests against
pinned.toml. Place the reference executable at `$V/before` and the candidate
at `$V/after`. For an initial control use the same executable twice. Both
file hashes are recorded. Each trial starts with an APFS copy, validates its
digest and times workspace creation, listing and application separately.
It replaces Cargo.toml and adds note.txt. It checks the source stays intact
before application, the exact paths and kinds, no refusals and the complete
result digest. Preparation, validation, editing and cleanup are untimed.

```sh
ledgerbook spec check crates/poet-sandbox-clone/measurements/workspace/pinned.toml
ledgerbook spec run crates/poet-sandbox-clone/measurements/workspace/pinned.toml
```

Set BATCH to the returned ID. Require 28 successful trials with seven per
group, then check every phase. An inconclusive comparison gives no evidence
of an improvement. Compare changes within each adapter, never by trading a
slower stage against a faster one.

```sh
set -e
ledgerbook summary --measurement poet-sandbox-pinned-workspace --batch "$BATCH" --require-completed
for adapter in disk layer; do
  for phase in clone list apply; do
    ledgerbook compare --measurement poet-sandbox-pinned-workspace --batch "$BATCH" \
      --observation "$phase" --a "$adapter-before" --b "$adapter-after" \
      --require-not-worse "$adapter-after"
  done
done
```

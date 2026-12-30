# Potion toolchain pack measurements

Historical and current ledgerbook benchmark suites for toolchain and userland packs (consolidated into `crates/ampoule-packs` under [ADR ku5f](../../docs/adr/2026-12-30-084854-ku5f-consolidate-toolchain-packs-into-ampoule-packs-and-pin-wave.md)).

## Suites

- [`compare-install`](compare-install/README.md): compares pack installation against host package managers and breaks down install phases.
- [`retry-batch`](retry-batch/README.md): measures download retry behavior across pack batches.
- [`step-2`](step-2/spec.toml) through [`step-7`](step-7/README.md): incremental bootstrap, rootfs creation, and installation milestones.
- [`x86-64-packs`](x86-64-packs/README.md): x86-64 pack install checks.

## Running and validation

Validate any spec from the repository root with `ledgerbook spec check <spec.toml>` and run it with `ledgerbook spec run <spec.toml>`. Inspect recorded results with `ledgerbook summary --measurement <name> --batch last --require-completed`.

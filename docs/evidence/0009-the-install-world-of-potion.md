# Evidence for ADR 0009: the install world of potion

The decision is in [ADR 0009](../adr/0009-the-install-world-of-potion.md).

## 2026-12-10: Checks of 2026-12-10

On this Mac, with the command built from `main` (commit `0372d87`):

- A guest's `wget` reached `static.rust-lang.org` and was refused for `example.com`. The refused request is a decision in the receipt, with `allowed` false.
- `rustup-init` with `--profile minimal --default-toolchain 1.100.1` installed `rustc 1.100.1` and `cargo 1.100.1` into the folder, which a later run used. A run added 198 files and applied them; its peak memory was 1.2 GiB.
- Two first installs into two new folders gave the same carboy digest, `b1bc621bec9bfb86becde15dfa89cfff400c33f6cca7e552c7f3fe84c1bf27d7`, over 199 entries (potion ADR 0001).

## 2026-12-10: Measurements

Recorded with ledgerbook (measurement `potion-step-2-install`, spec in potion's `measurements/potion/step-2/`). The batch ids are ledgerbook's.

| Measure | Result | Batch |
|---|---|---|
| First install, rust 1.100.1, wall time | median 299.6 s, min 275.3 s, max 323.9 s, n=2 passed; one of three runs did not pass (installer exit 1, cause not recorded) | `20261210T120322-70be` |
| Digest of the installed folder, three runs | `b1bc621b…27d7` in both passing runs (199 entries) | `20261210T120322-70be` |
| Cached pack, check by digest | median 0.071 ms, n=5, all passed | `20261210T131137-ab2c` |

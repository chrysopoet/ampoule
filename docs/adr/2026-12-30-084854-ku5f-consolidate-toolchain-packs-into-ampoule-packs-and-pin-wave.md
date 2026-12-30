# ADR chrysopoet/ampoule/ku5f: Consolidate toolchain packs into ampoule-packs and pin Wave-1 Git tag dependencies

Date: 2026-12-30

## Context

`ampoule` previously depended on sibling checkouts via `../../../../` relative paths for `potion` (ten workspace crates), `carboy` (four crates), and `belljar` (three crates). Project ADRs `chrysopoet/3rsm` and `chrysopoet/t82y` consolidate Chrysopoet into standalone Wave-1 building blocks built from a single `git clone`:

- Tier-0 foundation (`workroom`, `sequester`, `touchmark`) and `spile` are already tagged at `v0.1.0` and wired into `ampoule` via pinned Git tags.
- `belljar` absorbed `carboy` as internal workspace crates (`belljar-image`, `belljar-layer`, `belljar-erofs`, `belljar-fsevents`) and tagged `v0.1.0` (`chrysopoet/belljar/hfk2`).
- `potion` is retired as a standalone user-facing product name and absorbed into `ampoule` as `ampoule-packs` under ADR `chrysopoet/kftc` naming.

## Decision

1. **Consolidate `potion` and `ampoule-potion` into `crates/ampoule-packs`.**
   - `ampoule-packs` absorbs the core pack model, project-file detection, lockfile parser, registry host inference, and installer contract (`ampoule_packs::core`, with core types re-exported at the crate root), the host/filesystem/store adapters (`fs`, `host`, `store`), the pinned toolchain installers (`apk`, `rust`, `node`, `python`, `go`), test fakes behind `feature = "testkit"` (`testkit`), and the ampoule disk-image pack orchestration (`PackRef`, `Packs`, `ReadyPack`, `CaseFolder`, `bootstrap`, lock helpers).
   - Remove `crates/ampoule-potion`. `ampoule-packs` contains zero `unsafe` code.
   - Update all internal crates (`ampoule-policy`, `ampoule-vm`, `ampoule-install`, `ampoule-download`, `ampoule-testkit`, `ampoule-cli`, `ampoule-consumer`) to depend on `ampoule-packs`.

2. **Pin all Wave-1 Git dependencies to `v0.1.0` with local `[patch]` overrides.**
   - Add `belljar`, `belljar-hvf`, `belljar-image`, `belljar-layer`, `belljar-erofs`, and `belljar-testkit` at `git = "https://github.com/chrysopoet/belljar", tag = "v0.1.0"` to `[workspace.dependencies]` alongside `workroom`, `sequester`, `touchmark`, and `spile`.
   - Migrate `ampoule-belljar`, `ampoule-carboy`, `ampoule-clone`, and `ampoule-packs` from `carboy*` to `belljar-image`, `belljar-layer`, `belljar-erofs`, and `belljar-testkit`.
   - Add the matching `[patch."https://github.com/chrysopoet/belljar"]` block to `.cargo/config.toml.example` so co-development against sibling checkouts remains a single copy while standalone clones resolve only pinned tags.

3. **Enforce single-clone isolation in architecture tests.**
   - Update `crates/ampoule-cli/tests/architecture.rs` for `ampoule-packs` and `belljar-*`, and add a test rejecting any `potion`, external `carboy`, or `../../` relative path dependency across the workspace manifest and all crate manifests.

### Rejected alternatives

- **Importing `potion` as ten separate crates (`ampoule-packs-*`).** The ten crates total ~4.3k lines of tightly coupled pack detection, store, and installer logic; consolidating them into modules of one `ampoule-packs` crate avoids unnecessary workspace churn while preserving module boundaries and `testkit` gating.
- **Keeping `ampoule-potion` alongside `ampoule-packs`.** Retaining the retired product name contradicts ADRs `chrysopoet/3rsm`, `chrysopoet/t82y`, and `chrysopoet/kftc`.

## Consequences

- `ampoule` builds and tests from a single `git clone` with zero sibling checkouts.
- `crates/ampoule-potion` is removed; ADR claim check paths in `cz6e`, `m8p3`, and `kk9u` point to `crates/ampoule-packs/tests/packs.rs`.
- `ampoule-carboy` preserves byte-for-byte identical image and EROFS sidecar digests using `belljar-image`, `belljar-layer`, and `belljar-erofs`.
- `repos/potion` is superseded as a dependency of `ampoule`.

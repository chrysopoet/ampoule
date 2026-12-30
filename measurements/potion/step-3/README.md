# potion step 3 measurements (ADR f4mr)

`ensure` of rust 1.100.1 locked by digest, with an install world that refuses everything. Run from potion's checkout; the spec's `setup` clones a real pack folder from step 2 to `/tmp/potion-step-3/pack` and builds the example.

| Spec | Measurement | Measures |
|---|---|---|
| `ensure.toml` | `potion-step-3-ensure` | `ensure` answered by a host folder with an empty store (cell `host`), and by the store (cell `store`), with `measurements/host-cache/ensure_host.rs` of `potion-host` |

The results are in [ADR f4mr](../../../docs/adr/2026-12-30-084854-ku5f-consolidate-toolchain-packs-into-ampoule-packs-and-pin-wave.md).

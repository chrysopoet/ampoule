# ADR 0039: N worlds at once

[`spec.toml`](spec.toml) starts N copies of `ampoule vm run -- true` at once (N = 1, 2, 4, 8), over a workspace of one file, under [`policy.toml`](policy.toml). Each run is released together and records the time until the last copy ends, and each world's peak memory (`world_peak_footprint`, `world_peak_memory`).

- **Measurement:** `many-worlds`, groups `1`, `2`, `4`, `8`.
- **Needs:** a release build of `ampoule`, and the workspace folder `/tmp/ampoule-0039-world` with one file in it.
- **Decision and results:** [ADR 0039](../../docs/adr/0039-many-worlds-at-once.md).

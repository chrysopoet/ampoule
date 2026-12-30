# former ampoule ADR 0006: N concurrent builds

[`spec.toml`](spec.toml) starts N copies (1, 2, 4) of `ampoule vm run` that build a release binary of [`crate/`](crate), a 400-function crate with no dependencies, and run it, under [`policy.toml`](policy.toml). It records the time until the last copy ends and each world's peak memory.

- **Measurement:** `many-worlds-build`, groups `1`, `2`, `4`.
- **Needs:** a release build of `ampoule`, and the `rust` and `zig` packs, which the policy names and the first run fetches.
- **Decision and results:** [former ampoule ADR 0006](https://github.com/chrysopoet/chrysopoet).

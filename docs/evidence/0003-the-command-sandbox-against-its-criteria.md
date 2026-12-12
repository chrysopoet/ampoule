# Evidence for ADR 0003: the command sandbox against its criteria

The decision and the criteria are in [ADR 0003](../adr/0003-the-command-sandbox-against-its-criteria.md). Measured through the product with ledgerbook, on the developer's Mac, release builds, 20 runs per cell after 2 warm-up runs. The spec of each measurement is recorded with its runs. The piece is dated 2026-12-05. Its commands were then named `sandbox run`; they are now `vm run`.

| Criterion | Measurement | Result | Met |
|---|---|---|---|
| A boot until the agent answers, 250 ms median at most | `sandbox-boot`, observation `boot`, the `boot` example of `ampoule-krun` | median 153 ms (132 to 201) | yes |
| A request through the relay, 2 ms median at most | `sandbox-relay-cost`: 201 requests to a refused host, less the same loop starting a process | after the fix below: within the noise, at most about 0.3 ms a request | yes |
| A clone and a changeset of 100 ms at most for a project's workspace | `sandbox-cost`: `sandbox run -- true`, this repository's sources (125 files) less a workspace of one file | 13 ms more (272 against 258 ms median) | yes |

- `sandbox run -- true` takes 258 ms median (235 to 274) with a workspace of one file.
- With a workspace of 26,020 files (483 MB) it takes 2.30 s: about 2 s to copy, read and remove a large workspace. No criterion covers it; where the time goes is in [the evidence of ADR 0004](0004-a-workspace-read-by-several-threads.md).

## 2026-12-05: The relay before and after the fix

- The first measurement failed its criterion: 6.4 ms a request beyond starting a process (1,734 against 446 ms median for 201 requests).
- After the fix the relay's listener blocks in `accept`. The measurement in the table above is after it.

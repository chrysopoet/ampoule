# Evidence for ADR 0005: a whole harness in the guest

The decision is in [ADR 0005](../adr/0005-a-whole-harness-in-the-guest.md). This record is about harnesses in general; the runs below were made to find out whether the approach works, not to choose a harness. Each result is one run, by hand, not recorded in ledgerbook.

## 2026-12-06: Crush in the guest, 2026-12-06

Crush 0.105.0 ran from a read-only grant of a folder that held only its binary (about 100 MB), with its approvals off, in `/work`, and its configuration and data outside `/work`.

| Model server | Model | Result | Time |
|---|---|---|---|
| A fake server on the host, answering one shell call | none | The loop completed: the call ran in the guest and its file was in the changeset | 6.8 s |
| `llama-server`, llama.cpp build 12681, port 9931 | Qwen3.6-35B-A3B (GGUF) | Fixed a script that subtracted instead of adding, and checked it; one changed file | 16.7 s |
| `mlx_lm.server` 0.32.2, port 8080 | Qwen3.6-35B-A3B, 3-bit | The same; one changed file | 42 s |
| `mlx_lm.server`, port 8080 | Qwen3-4B, 4-bit | Never finished in five runs: once an invalid tool call, otherwise no call | |

The generic test of what ampoule provides passes in 1.4 seconds.

### What the runs show about the sandbox

- A model on either runtime is reached through a granted port, including 8080, where `mlx_lm.server` listens by default.
- A harness's own network requests are refused and recorded. Crush checked GitHub for a newer release on every run; the relay refused it, and the run named `hosts = ["api.github.com"]` as the line that would allow it, which a user of that harness should not add.
- Only the project's change is reviewed. The harness's configuration and data were in the guest, outside the changeset.

### What the runs do not show

- Which harness is best. The same check found that Codex CLI speaks only the Responses API, which `mlx_lm.server` does not serve; that Crush is FSL-1.1-MIT, source-available and not open source; and that opencode is MIT and about 130 MB. These are findings for the harness product's field check.
- How a model server is run. On a 24 GB machine `mlx_lm.server` ran out of GPU memory with the 16 GB model until started with `--prompt-cache-size 1 --kv-bits 4 --quantized-kv-start 0 --prefill-step-size 256`; that is a setting of the model server.

Not verified: Linux and Windows hosts; x86-64.

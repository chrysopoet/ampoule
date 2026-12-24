# ADR chrysopoet/ampoule/9n8d: A run's receipt key is made ready while the world boots

## Context

A run of `ampoule vm run` ends with a signed receipt: the boundary log is sealed with the user's receipt key, then the receipt is signed with it ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)). Measured on 2026-12-15 (ledgerbook `ampoule-world-run`, a command that does nothing, over potion's userland pack), a run took 83 ms at the median, and about 18 to 20 ms of it was the receipt's document. Nearly all of that was the first seal of the process, even for a log with no event: a seal after it costs 0.3 to 0.7 ms and a signature about 0.3 ms. The key is already in memory by then; what costs is the one-time set-up of the first seal, the same for every run, and it is paid after the world has ended, so it adds to the time the user waits.

## Decision

- **The receipt key warms itself in the background.** `ReceiptKey::warm` seals an empty log and drops it. `Vm::prepare` calls it on a thread of its own once the key is read, so the set-up runs beside the world's boot, and the receipt at the end finds it done. A run that fails early costs the thread and nothing else.
- **Nothing else changes.** The log, the seal and the signature are the same bytes as before; a test signs and verifies a receipt with a warmed key.
- **Measured** with the run's own command, before and after in one shuffled batch, so both see the same machine: the start run is faster by more than the claim's bound (claim c1).

## Consequences

- A run that does nothing ends about a quarter sooner. A longer run gains the same milliseconds, and so a smaller share.
- Its cost moves to a thread beside the boot, on a machine with a second core free. On one core it is paid by the run all the same, in the same place as before.
- `ampoule-receipt` has one more public method, which only a caller that knows when it is idle needs.

## Alternatives considered

- **Seal on the run's own thread, earlier (at prepare).** The same cost, in front of the boot instead of behind it: no gain.
- **Cache an expanded key in the secret store.** It would store a secret of a larger size to save what a thread hides; a larger secret is a worse thing to keep.
- **Leave it.** About 20 ms of 83 for the common small run is too much for work that can overlap.

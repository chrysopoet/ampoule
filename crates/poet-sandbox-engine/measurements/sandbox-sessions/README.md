# Sandbox sessions

Measure session forks, turns and concurrency. Use the guest programs and limits documented in the selected spec. Check every guest response before comparing elapsed times.

From the package root, check the Rust targets with `cargo check --offline --example fork --example hold --example swarm --example turns`.

From the repository root validate each spec, starting with `ledgerbook spec check crates/ampoule-belljar/measurements/sandbox-sessions/fork.toml`. Review inputs and limits before running. Keep run data in Ledgerbook.

## Fork priority

`priority.toml` uses the signed runner, pack and environment from `fork.toml`.
Use an absolute scratch path of at most 58 bytes on macOS to leave room for
the relay socket. On a case-sensitive filesystem keep the pack path exact.
The driver defaults to background priority and zero extra CPU workers.
The comparison uses a fixed 1.5 second lead and four incorrect predictions.
The direct cells make no predictions. Their priority labels provide duplicate
controls. Compare misses against their matching direct cell and the two
miss priorities against one another at the same worker count.

The busy cells run twelve threads on the host until the trial finishes.
Each worker stops after ten seconds even if the guest stalls. A trial that
outlives the load fails. The zero-worker cells leave normal host activity
in place. Child CPU time excludes these host threads. Result time starts
when the real call is known and ends before remaining forks are discarded.
It can include contention even though a missed adoption returns immediately.

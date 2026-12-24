# Sandbox sessions

Measure session forks, turns and concurrency. Use the guest programs and limits documented in the selected spec. Check every guest response before comparing elapsed times.

From the package root, check the Rust targets with `cargo check --offline --example fork --example hold --example swarm --example turns`.

From the repository root validate each spec, starting with `ledgerbook spec check crates/ampoule-belljar/measurements/sandbox-sessions/fork.toml`. Review inputs and limits before running. Keep run data in Ledgerbook.

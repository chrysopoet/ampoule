# ampoule-consumer

A stand-in for a product that starts programs. It has no code: its tests are the code. They use the library crates [`ampoule`](../ampoule/README.md), [`ampoule-process`](../ampoule-process/README.md), [`ampoule-sandbox`](../ampoule-sandbox/README.md) and [`ampoule-clone`](../ampoule-clone/README.md) only, never the command, so anything that only the command knows shows up as a test that cannot be written.

## What the tests do

1. Run a command with a time limit, and read its exit code, its output and its peak memory.
2. Start a server, wait with their own probe until it is ready, read its memory now and the tail of its standard error, and stop it.
3. Copy a folder, run a command in the copy, read what it changed, and apply it.
4. Run a command through `Sandbox::run` with the real copy and relay and a fake machine, read the receipt, and apply or discard the copy (ADR 0008).

It is also the shortest example of how a product uses ampoule: read `tests/consumer.rs`.

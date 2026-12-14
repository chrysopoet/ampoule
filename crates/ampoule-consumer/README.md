# ampoule-consumer

A stand-in for a product that starts programs. It has no code: its tests are the code. They use the library crates [`ampoule-sandbox`](../ampoule-sandbox/README.md), [`ampoule-clone`](../ampoule-clone/README.md) and [`ampoule-vm`](../ampoule-vm/README.md) only, never the command, with sequester's supervisor under them, so anything that only the command knows shows up as a test that cannot be written.

## What the tests do

1. Copy a folder, run a command in the copy, read what it changed, and apply it.
2. Run a command through `Sandbox::run` with the real copy and relay and a fake machine, read the receipt, and apply or delete the copy.
3. Keep a copy, apply and discard its changes from another thread and another process, and discard it between sessions (`tests/kept_sessions.rs`, `tests/kept_processes.rs`).
4. Run a real sandbox session through `ampoule-vm` alone: prepare, open, run, finish, apply, sign (`tests/vm_library.rs`, ignored by default).
5. Talk to its own program in a real guest over a typed channel: a listener granted with `add_channel`, the channel's guest example, messages whole and in order, and two in a row not held back by Nagle's algorithm (`tests/vm_library.rs`, ignored by default, ADR 34ff).
6. Keep a workspace's secret and the receipt key through `ampoule-vm`'s `Secrets`, with the secret store the product composes: the secret reaches the policy's rules, and a receipt signed with the kept key verifies (`tests/secrets.rs`).
7. Run on the tier the core chooses, with both tiers' fake machines: the belljar tier for a world that asks for nothing it lacks, with no relay, its own copy and shares only; the microVM for a host, a port, a socket, a terminal or a layer; and a request that names the belljar tier with a need it lacks refused before anything starts (`tests/tiers.rs`, ADR kk9u).
8. Name no image: the product's own policy text and the first policy ampoule writes leave `image_digest` out, and the checked policy carries the digest this build pins (`tests/image.rs`).

It is also the shortest example of how a product uses ampoule: read `tests/consumer.rs`.

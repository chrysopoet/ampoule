# poet-sandbox-consumer

A stand-in for a product that starts programs. It has no code: its tests are the code. They use the library crates [`poet-sandbox`](../poet-sandbox/README.md), [`poet-sandbox-clone`](../poet-sandbox-clone/README.md) and [`poet-sandbox-vm`](../poet-sandbox-vm/README.md) only, never the command, with poet-proc's supervisor under them, so anything that only the command knows shows up as a test that cannot be written.

## Loopback compute fixture

The ignored `vm_library` test `compute::loopback_compute` opens a host
listener on an ephemeral IPv4 loopback port and grants that single port
to one signed poet-vm session. The guest calls it on its own loopback.
An ungranted world cannot reach the listener. The host checks a fixed
operation, a small work budget and revocation on every call. The test
observes rejection while the transport remains open and confirms the
next session has no port. Closing the service releases the listener.

The receipt identifies the port only. Loopback does not authenticate a
local client. This test service has no secrets, device access or arbitrary
programs. A real host would have to authenticate the requesting session
and bound connections as well as work. Run the signed test with the
userland pack and runner described in `tests/vm_library.rs`.

## What the tests do

1. Copy a folder, run a command in the copy, read what it changed, and apply it.
2. Run a command through `Sandbox::run` with the real copy and relay and a fake machine, read the receipt, and apply or delete the copy.
3. Keep a copy, apply and discard its changes from another thread and another process, and discard it between sessions (`tests/kept_sessions.rs`, `tests/kept_processes.rs`).
4. Run a real sandbox session through `poet-sandbox-vm` alone: prepare, open, run, finish, apply, sign (`tests/vm_library.rs`, ignored by default).
5. Talk to its own program in a real guest over a typed channel: a listener granted with `add_channel`, the channel's guest example, messages whole and in order, and two in a row not held back by Nagle's algorithm (`tests/vm_library.rs`, ignored by default, ADR 34ff).
6. Keep a workspace's secret and the receipt key through `poet-sandbox-vm`'s `Secrets`, with the secret store the product composes: the secret reaches the policy's rules, and a receipt signed with the kept key verifies (`tests/secrets.rs`).
7. Boot a world over its root image with a fake machine: the relay, the sandbox's copy and every grant a share, and a world with a host, a port or a socket with the relay and its links (`tests/world.rs`, ADR kk9u).
8. Show a seed to a session over a layer with a fake machine: the receipt names it, what the guest wrote at its path is neither reviewed nor applied nor kept, and a seed at a path the guest is shown is refused before a copy is made (`tests/seeds.rs`).

It is also the shortest example of how a product uses poet-sandbox: read `tests/consumer.rs`.

# Evidence for ADR 0007: a typed channel over a granted host socket

The decision and the criteria are in [ADR 0007](../adr/0007-a-typed-channel-over-a-host-socket.md). Results are of 2026-12-09.

## 2026-12-09: Why Nagle is turned off

A product that wrote JSON lines over the carrier paid about 40 ms for each small message after the first, because the carriers' TCP sides had Nagle's algorithm on. This is what [ADR 0001](../adr/0001-ampoule-product.md) turned off in the carriers.

## 2026-12-09: Criteria

| Criterion | How it is checked | Result |
|---|---|---|
| A small message makes a round trip host to guest | ledgerbook `channel-round-trip`, cell `channel`: 10 runs, each the median of 200 round trips of 16 bytes through a real guest | 69.2 µs median (53.5 to 75.6); on the host alone, over a socket pair, 6.4 µs (4.8 to 7.1) |
| Two small messages in a row are not held back by Nagle's algorithm | Deterministic: each frame is one write (`tests/channel.rs`), and a channel over TCP has Nagle off. Opt-in real-VM: the consumer test bounds the median exchange at 30 ms | Both pass. The same guest example with Nagle left on: the consumer test fails at 51.9 ms, and cell `nagle-on` measures 52.2 ms (50.3 to 52.7) for two messages against 72.8 µs (56.7 to 87) |
| The frame reader survives any input | Property and fuzz tests with a fixed seed: random bytes, altered frames, lengths over the limit; every sequence round-trips | Pass, 512 cases each |
| Order, ends, refusals, cancels and the listener | `tests/channel.rs` | Pass |
| A product uses it through the library alone | `ampoule-consumer`'s real-VM test: listener, `add_channel`, the guest example, 50 exchanges, end | Pass on this Mac |

## 2026-12-09: Size of the command

The command ships 134 crates on macOS against 133 before (`cargo tree -e normal -p ampoule-cli`): the new crate, with no external crate of its own.

Ttrpc's and Firecracker's descriptions are from their documentation, not from use; nothing was measured on them.

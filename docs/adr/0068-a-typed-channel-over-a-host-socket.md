---
number: 0068
title: "A typed channel between the host and a guest's program, over a granted host socket"
type: piece
status: Approved
date: 2026-12-09
amends: []
needs: [0003, 0010, 0047, 0049, 0050]
---
# ADR 0068: A typed channel between the host and a guest's program, over a granted host socket

Approved by the owner's standing instruction of 2026-12-09 to approve ampoule's ADRs with the recommended options.

## Context

A product that runs its own program in a guest, such as an agent loop, talks to it over a host socket the session grants ([ADR 0047](0047-a-host-socket-as-a-grant.md)): the host listens on a Unix socket, and the guest's program connects at `127.0.0.1:PORT`. ampoule carries the bytes and nothing more, so each such product writes its own framing over them. One that did, in JSON lines, paid about 40 ms for each small message after the first, because the carriers' TCP sides had Nagle's algorithm on; [ADR 0050](0050-a-carried-connection-sends-each-write-at-once.md) turned it off in the carriers. The guest's program still opens its own TCP connection to the forwarder, and that one is the program's: a program that does not turn Nagle off has the same delay again, and no test of ampoule shows it.

Every caller needs the same few things: whole messages, in order, a size limit checked before memory is taken, a way to stop a wait from another thread, and Nagle off on its TCP end. Written by each caller, each is a place for that bug class.

### The field, checked on 2026-12-09

| Option | What it does | For this |
|---|---|---|
| ampoule's own wire (`ampoule-wire`) | A frame is a 4-byte big-endian length and its bytes, refused over a limit before allocation, with property tests ([ADR 0010](0010-property-and-fuzz-tests-of-the-parsers.md)) | The framing, already tested; its reader and writer were private |
| tokio-util `LengthDelimitedCodec` | The same frame shape (big-endian `u32` length, by default) | An async runtime and a dependency for 20 lines ampoule already has; the guest's program would need tokio |
| containerd's ttrpc (Kata's agent) | A 10-byte header: length, stream id, type, flags; data capped at 4 MB. Streams close with a flag; the protocol has no cancel and no reset | Request and response semantics, protobuf above it: a protocol, which this channel must not hold |
| Firecracker's vsock | A guest's connection to the host reaches `uds_path_PORT`; the host's to the guest sends `CONNECT PORT\n`. After that, no framing: "applications must define their own message boundaries" | The same gap ampoule leaves today |

ttrpc's and Firecracker's descriptions are from their documentation, not from use. Nothing here was measured on them.

## Decision

- **A crate of its own, `ampoule-channel`, that depends only on `ampoule-wire`.** A program in a guest links it with nothing of the VM sandbox; the host links the same crate. `ampoule-vm` re-exports it as `ampoule_vm::channel` and adds `Prepared::add_channel(&listener, port)`, which grants the listener's socket by the rules of `add_socket`.
- **The frame is the wire's.** `ampoule-wire` makes its frame reader and writer public, `read_frame(from, limit)` and `write_frame(to, payload, limit)`, so there is one frame parser. A channel's payload is a kind byte and its bytes: 0 a message, 1 the end, 2 a cancel. A frame of no known kind, or an end or cancel with bytes, is `channel_malformed`.
- **One write for each frame,** its length and bytes together, so no small write waits for an acknowledgement. **A channel over TCP turns Nagle off** (`Channel::connect`, `Channel::over_tcp`), on the guest's end too.
- **Ordered, and shared safely.** `Channel` has `send`, `receive`, `end`, `split` into a `Sender` (cloneable; a frame is written whole under a lock, so the messages of many threads never interleave) and a `Receiver`. `receive` gives `None` after the peer's end, every time.
- **A limit for each channel,** 1 MiB unless set, at most 16 MiB. A message over it is refused on send before anything is written, and the channel goes on; on receive, before anything is allocated, and the channel is broken (`channel_broken` after).
- **Cancellable.** A `Canceller`, from any thread, wakes a waiting `receive` and makes later calls on this end `channel_cancelled`. It writes a cancel frame when it can without waiting, and shuts the connection down either way, so the peer reads `channel_peer_cancelled` or `channel_cut`, never a hang. `Listener::canceller()` stops a waiting `accept`.
- **The host's end is `Listener`** (Unix only, as the VM sandbox is): it binds a socket only its owner may open (mode 0600, set right after the bind, so the caller's folder should be its own as well), and removes it when dropped. A file already at the path is not replaced.
- **Errors carry a code:** `channel_io`, `channel_too_large`, `channel_limit_invalid`, `channel_malformed`, `channel_cut`, `channel_cancelled`, `channel_peer_cancelled`, `channel_ended`, `channel_broken`, listed in `ChannelError::CODES`. No command uses the channel, so `ampoule schema` does not list them.
- **It carries bytes and holds no harness:** no request ids, no message types, no encoding of what is inside.

### Criteria

| Criterion | How it is checked | Result, 2026-12-09 |
|---|---|---|
| A small message makes a round trip host to guest | ledgerbook `channel-round-trip`, cell `channel`: 10 runs, each the median of 200 round trips of 16 bytes through a real guest | 69.2 µs median (53.5 to 75.6); on the host alone, over a socket pair, 6.4 µs (4.8 to 7.1) |
| Two small messages in a row are not held back by Nagle's algorithm | Deterministic: each frame is one write (`tests/channel.rs`), and a channel over TCP has Nagle off. Opt-in real-VM: the consumer test bounds the median exchange at 30 ms | Both pass. The same guest example with Nagle left on: the consumer test fails at 51.9 ms, and cell `nagle-on` measures 52.2 ms (50.3 to 52.7) for two messages against 72.8 µs (56.7 to 87) |
| The frame reader survives any input | Property and fuzz tests with a fixed seed (ADR 0010's form): random bytes, altered frames, lengths over the limit; every sequence round-trips | Pass, 512 cases each |
| Order, ends, refusals, cancels and the listener | `tests/channel.rs` | Pass |
| A product uses it through the library alone | `ampoule-consumer`'s real-VM test: listener, `add_channel`, the guest example, 50 exchanges, end | Pass on this Mac |

## Consequences

**Positive**
- A product talks to its program in a guest without writing framing, and without the Nagle delay, on both ends.
- A wait can be stopped from another thread, so a product that stops a session does not leave a thread blocked on a read.
- One frame parser for the agent's messages and the channel's.

**Negative**
- One more crate, and `ampoule-wire` has two more public functions. The command ships 134 crates on macOS against 133 before (`cargo tree -e normal -p ampoule-cli`): `ampoule-channel` alone, with no external crate.
- A guest program in another language implements the frame itself: the format is in the crate's README, and is small.
- The guest's end is built for Linux by the product: the real-VM test needs `ampoule-channel`'s example built for `aarch64-unknown-linux-musl`, which this Mac does with rustup's toolchain and `rust-lld`.
- Not verified: Linux behaviour on a real machine (its tests run in crosscheck's container, with Unix sockets; the real-VM test waits for step 38's machine), and Windows behaviour, where it is built and linted only and there is no listener.

## Alternatives considered

- **The channel in `ampoule-vm`,** as the plan first named it. A guest's program would link the VM sandbox's composition, with libkrun's adapter and the relay. Rejected: a crate of its own, re-exported by `ampoule-vm`.
- **The channel in `ampoule-wire`.** It is the agent's protocol with the host; the channel is a caller's. Rejected, though the frame is shared.
- **tokio-util's codec, or ttrpc.** An async runtime, or a protocol with requests and streams, for a channel that carries bytes. Rejected.
- **JSON lines.** No limit before allocation without a reader of its own, and a message cannot hold a newline unescaped. Rejected.
- **A cancel that always tells the peer,** by waiting for the frame to be written. A peer that does not read would make the cancel hang. Rejected: the peer sees a cut instead.

## Open questions

- Whether a product wants a channel the guest listens on and the host connects to, through a guest port shown on the host, which ampoule does not have yet. Not until a caller asks.

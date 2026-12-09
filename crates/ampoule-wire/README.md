# ampoule-wire

The messages between the host and the agent in a guest, and their encoding ([ADR 0003](../../docs/adr/0003-the-command-sandbox.md)). It depends on nothing, so the agent that links it stays small, and the host reads what a guest sends with decoders that are strict and bounded.

## Messages

| Request | Answered with |
|---|---|
| `Ping` | `Pong` |
| `Check` | `Checked`: the agent's build identity, the network interfaces (a guest has none) and the mounts, for the start checks |
| `Run` | `Output` (any number, in order, each with its stream), then one `Exited` (`Code` or `Signal`); or one `Refused` (`NoProgram`, `NotFound`, `NotAllowed`, `Other`) when nothing started |
| `Terminal` | A `Run` on a terminal of the given rows and columns ([ADR 0029](../../docs/adr/0029-a-terminal-in-the-guest.md)): answered as a `Run`, the terminal's bytes as standard output. Until it ends the host may send `Input` and `Resize` on the same connection; it is the last request of its connection |

`HOST_PORT_BASE` (65536) is the vsock port base of host ports ([ADR 0030](../../docs/adr/0030-a-host-port-as-a-grant.md)): vsock port `HOST_PORT_BASE + PORT` reaches `PORT` on the host's loopback.

A `Run` is a program and its arguments, started with no shell, with an optional folder and variables. While it runs, the host sends nothing more on its connection; closing the connection stops the command ([ADR 0021](../../docs/adr/0021-the-sandbox-session.md)).

## Encoding

A frame is a length (4 bytes, big-endian, at most `MAX_FRAME`, 1 MiB) and that many bytes. A payload is a tag byte and its fields: numbers big-endian, a byte string as its length and bytes, a list as its count (at most `MAX_ITEMS`, 4096) and items, a flag as 0 or 1. Every function reads from an `io::Read` and writes to an `io::Write`: `read_request`, `write_request`, `read_response`, `write_response`. `read_frame(from, limit)` and `write_frame(to, payload, limit)` are the frame alone, with a limit of the caller's; [`ampoule-channel`](../ampoule-channel/README.md) frames its messages with them ([ADR 0068](../../docs/adr/0068-a-typed-channel-over-a-host-socket.md)). A frame is written in one write.

## What the decoders refuse

A frame over the limit (before anything is allocated), a payload that ends early, an unknown tag, a flag or enum value out of range, text that is not UTF-8, a list over the limit or longer than the bytes left, and bytes after the message. Each has its own `WireError`; a connection cut inside a frame is an `Io` error, and one that ends between frames is `None`.

`tests/wire.rs` has an example of each refusal. `tests/properties.rs` ([ADR 0010](../../docs/adr/0010-property-and-fuzz-tests-of-the-parsers.md)) checks, with a fixed seed: every generated message decodes to itself; a payload that decodes to a message is the one encoding of that message; random and altered frames never make a decoder panic; and a frame over the limit is refused whatever follows.

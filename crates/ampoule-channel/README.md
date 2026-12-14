# ampoule-channel

A typed channel between a program on the host and a program in a guest, over a host socket the session grants ([ADR 34ff](../../docs/adr/2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md), [ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): framed, ordered and cancellable. It carries messages of bytes and holds no protocol above them. It depends only on [`ampoule-wire`](../ampoule-wire/README.md), whose frame it uses, so a program in a guest links it alone. [`ampoule-vm`](../ampoule-vm/README.md) re-exports it as `ampoule_vm::channel`.

## Interface

| Item | Is |
|---|---|
| `Listener::bind(path)`, `bind_with_limit` | The host's end (Unix only): a socket only its owner may open (mode 0600 right after the bind; put it in a folder of the owner's), removed when dropped. `path()` is what to grant (`Prepared::add_channel`); `accept()` gives a `Channel`; `canceller()` stops a waiting `accept` |
| `Channel::connect(address)`, `over_tcp(stream)` | The guest's end, at `127.0.0.1:PORT`, with Nagle's algorithm off |
| `Channel::new(stream)`, `with_limit(stream, limit)` | A channel over any `Stream` (TCP, Unix, or a test's own) |
| `send`, `receive`, `end`, `split`, `canceller`, `limit` | One message out; the next message in, `None` after the peer's end; this end's end; a cloneable `Sender` and a `Receiver` for two threads |
| `Canceller::cancel` | From any thread: a waiting `receive` and every later call on this end give `channel_cancelled`; the peer reads `channel_peer_cancelled`, or `channel_cut` when the cancel could not be written at once |
| `ChannelError` | `code()` and `CODES`: `channel_io`, `channel_too_large`, `channel_limit_invalid`, `channel_malformed`, `channel_cut`, `channel_cancelled`, `channel_peer_cancelled`, `channel_ended`, `channel_broken` |
| `DEFAULT_LIMIT`, `MAX_LIMIT` | 1 MiB unless a limit is set; at most 16 MiB. Both ends use the same |

## The frame

For a program in another language: a frame is a length (4 bytes, big-endian) and that many bytes. The first byte is the kind: 0 a message (the rest of the bytes), 1 the end, 2 a cancel (no more bytes). A length over the limit plus one is refused before anything is read after it. Each frame is written in one write.

## Example

On the host, with a session prepared by `ampoule-vm`:

```rust
let listener = ampoule_vm::channel::Listener::bind("/tmp/app/channel.sock")?;
prepared.add_channel(&listener, 7100);
// ... open the session, start the guest's program, then:
let mut channel = listener.accept()?;
channel.send(b"hello")?;
let reply = channel.receive()?;
```

In the guest: `examples/echo.rs`, which sends back what it receives:

```rust
let mut channel = ampoule_channel::Channel::connect(("127.0.0.1", 7100))?;
while let Some(message) = channel.receive()? {
    channel.send(&message)?;
}
channel.end()?;
```

## Tests

- `tests/channel.rs`: order both ways, the end, limits on send and receive, malformed and cut frames, one write for each frame, a cancel of a waiting receive and of a send whose peer does not read, eight threads on one sender, the listener and its mode, and Nagle off over TCP.
- `tests/properties.rs`: property and fuzz tests of the frame reader with a fixed seed ([ADR p34v](../../docs/adr/2026-12-05-114052-p34v-how-the-sandbox-is-tested.md)).
- The real-VM test is in [`ampoule-consumer`](../ampoule-consumer/README.md) (`tests/vm_library.rs`, ignored by default). It needs the guest's end built for Linux: `cargo build --release --example echo -p ampoule-channel --target aarch64-unknown-linux-musl`, named by `AMPOULE_TEST_CHANNEL_GUEST`.

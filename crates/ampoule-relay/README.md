# ampoule-relay

The adapter of the core's `Egress` port ([ADR 0003](../../docs/adr/0003-the-command-sandbox.md), [ADR 0073](../../docs/adr/0073-the-relay-moves-to-spile.md)): the host side of a guest's network. A guest's requests go through [spile](https://github.com/chrysopoet/spile)'s relay, `spile-relay`, which enforces the world's rules; spile's README says what it answers to each request. This crate opens it with ampoule's placeholder, and carries the links to the host's ports and sockets itself.

Depends on [`ampoule-sandbox`](../ampoule-sandbox/README.md), `spile-relay` and `tempfile`. Unix only: on Windows the crate is empty, so a world with a relay cannot be made there.

## Interface

| Item | Is |
|---|---|
| `RelayEgress::new(folder)` | An `Egress`. Each relay and link has a Unix socket in a folder of its own under `folder` |
| `RelayEgress::with_resolver(folder, f)` | Looks names up with `f`, still refusing a private address ([ADR 0031](../../docs/adr/0031-host-patterns-through-the-relay.md)) |
| `with_upstream_roots(pem)` | Checks inspected hosts ([ADR 0017](../../docs/adr/0017-https-inspection.md)) against these roots |
| `RelayEgress::with_local_resolver(folder, f)` | Does not check the address, for a stand-in in a test. Only with the `test-stand-ins` feature, which the product never enables; the krun tests turn it on |
| `open(rules)` | spile's relay, as a `Relay`. A relay that cannot listen is `egress_failed` |
| `open_port(port)` | A Unix socket whose every connection is carried, byte for byte, to `127.0.0.1:PORT` on the host ([ADR 0030](../../docs/adr/0030-a-host-port-as-a-grant.md)), each write sent at once ([ADR 0050](../../docs/adr/0050-a-carried-connection-sends-each-write-at-once.md)) |
| `open_socket(path)` | The same to the host's Unix socket `path`, connected when each connection comes, so a service that starts again is reached ([ADR 0047](../../docs/adr/0047-a-host-socket-as-a-grant.md)) |

A socket path must be under 100 bytes, because macOS limits Unix socket paths to 104.

## Tests

`tests/contract.rs` runs the `Egress` contract of [`ampoule-testkit`](../ampoule-testkit/README.md), the same cases as the fake's, against spile's relay through this adapter. The relay's own tests are spile's. A unit test checks that a link to a port sends each write at once.

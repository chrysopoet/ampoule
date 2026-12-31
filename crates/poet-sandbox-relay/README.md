# poet-sandbox-relay

The adapter of the core's `Egress` port ([ADR cz6e](../../docs/adr/sandbox-architecture.md)): the host side of a guest's network. A guest's requests go through `poet-proxy`'s relay, `poet-proxy-relay`, which enforces the world's rules; `poet-proxy`'s README says what it answers to each request. This crate opens it with `poet-sandbox`'s placeholder, and carries the links to the host's ports and sockets itself.

Depends on [`poet-sandbox`](../poet-sandbox/README.md), `poet-proxy-relay` and `tempfile`. Unix only: on Windows the crate is empty, so a world with a relay cannot be made there.

## Trusting a destination

Bind a secret only to a host you trust to keep it confidential. The guest
uses a placeholder. The relay supplies the value in the outbound
`Authorization` header for the bound host. The guest can read the response,
including any value the host echoes back. If a service reflects request
headers, leave the secret unbound.

The [synthetic checks](../poet-sandbox-vm/measurements/worlds/criteria.md#secret-boundary)
cover a fixed reply and an echoed value. Searching a paused guest for the
literal bytes cannot exclude shorter-lived, split or encoded copies.

## Interface

| Item | Is |
|---|---|
| `RelayEgress::new(folder)` | An `Egress`. Each relay and link has a Unix socket in a folder of its own under `folder` |
| `RelayEgress::with_resolver(folder, f)` | Looks names up with `f`, still refusing a private address |
| `with_upstream_roots(pem)` | Checks inspected hosts against these roots |
| `RelayEgress::with_local_resolver(folder, f)` | Does not check the address, for a stand-in in a test. Only with the `test-stand-ins` feature, which the product never enables; the VM engine's tests turn it on |
| `open(rules)` | `poet-proxy`'s relay, as a `Relay`. A relay that cannot listen is `egress_failed` |
| `open_port(port)` | A Unix socket whose every connection is carried, byte for byte, to `127.0.0.1:PORT` on the host, each write sent at once |
| `open_socket(path)` | The same to the host's Unix socket `path`, connected when each connection comes, so a service that starts again is reached |

A socket path must be under 100 bytes, because macOS limits Unix socket paths to 104.

## Tests

`tests/contract.rs` runs the `Egress` contract of [`poet-sandbox-testkit`](../poet-sandbox-testkit/README.md), the same cases as the fake's, against `poet-proxy`'s relay through this adapter. The relay's own tests are `poet-proxy`'s. A unit test checks that a link to a port sends each write at once.

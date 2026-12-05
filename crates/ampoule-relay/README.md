# ampoule-relay

The relay of the sandbox ([ADR 0004](../../docs/adr/0004-the-sandbox-mechanism.md), [ADR 0005](../../docs/adr/0005-the-command-sandbox.md)): the host side of a guest's network. It implements the `Egress` port of [`ampoule-sandbox`](../ampoule-sandbox/README.md) and depends on that crate only.

## What it does

`RelayEgress::new(folder)` is an `Egress`. `open(rules)` makes a Unix socket in a folder of its own, and serves each connection on a thread:

| The request | The relay |
|---|---|
| for a host the rules allow | replaces the placeholder of a secret bound to that host in its `Authorization` header with the real value, and forwards it to the host (port 80 unless the `Host` header gives one). The answer goes back unchanged |
| for any other host | answers `403` with `{"code":"egress_denied","host":...}` and does not connect |
| not an HTTP/1.x request, or with no single `Host` (in origin form) | answers `400` and takes no decision |
| for an allowed host that cannot be reached | answers `502` with `upstream_unreachable` |
| `CONNECT host:443` (HTTPS, ADR 0010) for an allowed host, with no secret bound to it | connects, answers `200 Connection Established`, and copies bytes both ways without reading them |
| `CONNECT` for a host that is not allowed | answers `403` with `egress_denied`, as for plain HTTP |
| `CONNECT` to a port other than 443 | answers `403` with `egress_denied` and the port |
| `CONNECT` to a host with a secret bound to it | answers `403` with `inspection_required`: a tunnel cannot carry a secret (ADR 0010) |

- **Proxy clients** send absolute-form requests (`GET http://host/path`); the relay takes the host from the authority and sends the request on in origin form.
- **One request per connection.** The forwarded head says `Connection: close`, so the host ends its answer and the relay ends with it.
- **Decisions are recorded** in the order taken (`Relay::decisions`): host, port, path without its query (empty for a tunnel), allowed, and how many placeholders were replaced. A header value, a secret, or a byte of a tunnel is never recorded.
- **`close`** stops listening, waits for the requests in progress, and returns the decisions. Dropping the relay does the same and removes the socket.
- **`with_resolver`** replaces the system's name lookup. Tests use it to send an allowed name to a stand-in on this machine.

## Limits

- HTTPS is a tunnel: the relay does not read it, so it cannot substitute a secret there (ADR 0010). Inspection for secret-bound hosts is a separate decision (ADR 0004 names its checks).
- A tunnel with no traffic for 30 seconds is ended, as any connection is.
- A request head over 64 KiB is refused with `400`. A body is forwarded as it comes.
- The socket path must be under 100 bytes, because macOS limits Unix socket paths to 104.
- The relay is Unix only. On Windows the crate is empty, so a world with a relay cannot be made there.

## Tests

`tests/relay.rs` checks the requests, the substitution, the refusals and the tunnel against stand-ins on this machine. `tests/contract.rs` runs the egress contract of [`ampoule-testkit`](../ampoule-testkit/README.md), the same cases as the fake's. The listener blocks in `accept`, so a request is taken at once ([ADR 0013](../../docs/adr/0013-the-command-sandbox-against-its-criteria.md)).

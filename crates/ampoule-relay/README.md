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

- **Proxy clients** send absolute-form requests (`GET http://host/path`); the relay takes the host from the authority and sends the request on in origin form.
- **One request per connection.** The forwarded head says `Connection: close`, so the host ends its answer and the relay ends with it.
- **Decisions are recorded** in the order taken (`Relay::decisions`): host, path without its query, allowed, and how many placeholders were replaced. A header value or a secret is never recorded.
- **`close`** stops listening, waits for the requests in progress, and returns the decisions. Dropping the relay does the same and removes the socket.
- **`with_resolver`** replaces the system's name lookup. Tests use it to send an allowed name to a stand-in on this machine.

## Limits

- Plain HTTP only. HTTPS needs the checks [ADR 0004](../../docs/adr/0004-the-sandbox-mechanism.md) names, and its own decision.
- A request head over 64 KiB is refused with `400`. A body is forwarded as it comes.
- The socket path must be under 100 bytes, because macOS limits Unix socket paths to 104.
- The relay is Unix only. On Windows the crate is empty, so a world with a relay cannot be made there.

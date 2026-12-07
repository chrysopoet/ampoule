# ampoule-relay

The relay of the sandbox ([ADR 0004](../../docs/adr/0004-the-sandbox-mechanism.md), [ADR 0005](../../docs/adr/0005-the-command-sandbox.md)): the host side of a guest's network. It implements the `Egress` port of [`ampoule-sandbox`](../ampoule-sandbox/README.md), and depends on that crate and, for HTTPS ([ADR 0020](../../docs/adr/0020-https-inspection.md)), on `rustls` (with `ring`), `rcgen`, `webpki-roots` and `time`.

## What it does

`RelayEgress::new(folder)` is an `Egress`. `open(rules)` makes a Unix socket in a folder of its own, and serves each connection on a thread:

| The request | The relay |
|---|---|
| for a host the rules allow | replaces the placeholder of a secret bound to that host in its `Authorization` header with the real value, and forwards it to the host on port 80. Another port in the `Host` header is refused with `403` and `egress_denied` (ADR 0010). The answer goes back unchanged |
| a connection to a port link | `Egress::open_port(PORT)` opens a Unix socket whose every connection is carried, byte for byte, to `127.0.0.1:PORT` on the host ([ADR 0034](../../docs/adr/0034-a-host-port-as-a-grant.md)) |
| a connection to a socket link | `Egress::open_socket(PATH)` does the same to the host's Unix socket `PATH`, connected when each connection comes, so a service that starts again is reached; nothing there closes the guest's connection ([ADR 0054](../../docs/adr/0054-a-host-socket-as-a-grant.md)) |
| for any other host | answers `403` with `{"code":"egress_denied","host":...,"policy_line":"hosts = [...]"}`, the policy's `hosts` line with the host added ([ADR 0028](../../docs/adr/0028-a-denial-names-the-policy-line.md)), and does not connect. For an allowed host refused for another reason, `policy_line` is `null` |
| not an HTTP/1.x request, or with no single `Host` (in origin form) | answers `400` and takes no decision |
| for an allowed host that cannot be reached | answers `502` with `upstream_unreachable` |
| for a name that resolves to a private or special address (ADR 0035) | answers `403` with `egress_denied` and `"policy_line":null`, and does not connect |
| `CONNECT host:443` (HTTPS, ADR 0010) for an allowed host, with no secret bound to it | connects, answers `200 Connection Established`, and copies bytes both ways without reading them |
| `CONNECT` for a host that is not allowed | answers `403` with `egress_denied`, as for plain HTTP |
| `CONNECT` to a port other than 443 | answers `403` with `egress_denied` and the port |
| for a name that resolves to a private or special address, or a `*` entry that allows any host (ADR 0035, ADR 0036) | answers `403` with `egress_denied` and `"policy_line":null` for a private address, and does not connect; a public address is connected to |
| `CONNECT host:443` to a host with a secret bound to it | inspects it (ADR 0020): answers `200`, completes TLS with the guest with a certificate for the host from the run's authority, refuses a server name that is not the host, reads one request, replaces the placeholder, and sends it to the host over TLS with the host's certificate checked |
| `GET https://host/path` (a proxy client that leaves TLS to the proxy, as BusyBox `wget`) for an allowed host | sends it to the host over TLS on port 443, with the host's certificate checked, replacing the placeholder for a bound host; another port is refused with `403` |
| an HTTPS host whose certificate does not check | answers `502` with `upstream_certificate`, and sends nothing |
| an HTTPS request with a body that is not given by `Content-Length` | answers `411` with `length_required` |

- **Proxy clients** send absolute-form requests (`GET http://host/path`); the relay takes the host from the authority and sends the request on in origin form.
- **One request per connection.** The forwarded head says `Connection: close`, so the host ends its answer and the relay ends with it.
- **Decisions are recorded** in the order taken (`Relay::decisions`): host, port, path without its query (empty for a tunnel), allowed, the entry that allowed it (`allowed_by`, a name or a `*.` pattern), the address it reached (`address`), and how many placeholders were replaced. A header value, a secret, or a byte of a tunnel is never recorded.
- **`close`** stops listening, waits for the requests in progress, and returns the decisions. Dropping the relay does the same and removes the socket.
- **`with_resolver`** replaces the system's name lookup and keeps the check that the address is public (ADR 0035).
- **`with_local_resolver`** does not check the address, so a test can send an allowed name to a stand-in on this machine. It exists only with the `test-stand-ins` feature, which the product never enables; the crate's own tests and the krun tests turn it on.
- **The run's authority** (ADR 0020) is made when the relay opens, if a host has a secret bound to it: an ECDSA P-256 key, in memory only, and a certificate valid for a day, which `Relay::trust_anchor` gives so the guest can trust it.
- **`with_upstream_roots(pem)`** replaces the Mozilla roots (`webpki-roots`) an HTTPS host's certificate is checked against. Tests use it with a stand-in host.

## Limits

- A tunnel to a host with no secret is not read, so the receipt records the connection, not its requests (ADR 0010).
- HTTPS that the relay reads (an inspected tunnel, an `https://` URL) carries one request for each connection.
- A tunnel with no traffic for 30 seconds is ended, as any connection is.
- A request head over 64 KiB is refused with `400`. A body is forwarded as it comes.
- The socket path must be under 100 bytes, because macOS limits Unix socket paths to 104.
- The relay is Unix only. On Windows the crate is empty, so a world with a relay cannot be made there.

TLS, on both sides of an inspected tunnel and for an `https://` URL, uses rustls's `aws-lc-rs` provider: the key exchange offers the post-quantum hybrid X25519MLKEM768 first ([ADR 0051](../../docs/adr/0051-post-quantum-cryptography.md)). The run's authority stays ECDSA P-256 (ADR 0020).

## Tests

`tests/relay.rs` checks the requests, the substitution, the refusals and the tunnel against stand-ins on this machine. `tests/inspect.rs` checks HTTPS against a stand-in host whose certificate a test authority signed: the inspected tunnel (the real value reaches the host, a wrong server name and a host whose certificate does not check get nothing, a chunked body gets `411`, and both sides negotiate X25519MLKEM768 in a full handshake, without a retry) and the `https://` form. `tests/contract.rs` runs the egress contract of [`ampoule-testkit`](../ampoule-testkit/README.md), the same cases as the fake's. The listener blocks in `accept`, so a request is taken at once ([ADR 0013](../../docs/adr/0013-the-command-sandbox-against-its-criteria.md)).

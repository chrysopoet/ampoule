---
number: 0020
title: "HTTPS inspection: a certificate authority for each run, so a secret reaches an HTTPS host it is bound to"
type: piece
status: Approved
date: 2026-12-05
amends: [0010]
needs: [0004, 0005, 0010, 0011]
---
# ADR 0020: HTTPS inspection: a certificate authority for each run, so a secret reaches an HTTPS host it is bound to

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0010](0010-https-through-the-relay.md) carries HTTPS as a tunnel the relay does not read, and refuses a tunnel to a host with a secret bound to it (`inspection_required`), because the relay cannot replace the placeholder inside TLS. A command that sends a token to an HTTPS host (a registry, an API) cannot run in the sandbox. ADR 0010 names inspection as the next piece, and [ADR 0004](0004-the-sandbox-mechanism.md) the checks it needs: the server name, the host's certificate, and the address the relay connects to.

What the pieces already give:
- **Each run boots a clone of its image** ([ADR 0011](0011-the-image-of-a-run.md)), so a run can add to its guest's trust without changing the image.
- **The images hold a trust bundle,** `/etc/ssl/certs/ca-certificates.crt`, which the guest's HTTPS clients (BusyBox `wget` with `ssl_client`, and the toolchains) check certificates against.
- **The relay resolves every host itself,** so the guest never chooses the address.

## Decision

### Two ways a client asks for HTTPS

Checked in the guest: BusyBox `wget` does not send `CONNECT` through a proxy. It sends `GET https://host/path` to the proxy, in plain text, and leaves TLS to it. Other clients (curl, cargo) send `CONNECT`. The relay serves both:

- **An `https://` URL sent to the proxy:** the relay makes the TLS connection to the host itself, for any allowed host, on port 443 only, with the checks below (its own resolution, the host's certificate), and replaces the placeholder for a host the secret is bound to. The guest does no TLS, so it needs no authority; the relay reads the request, as it must to send it.
- **A `CONNECT` tunnel:** to a host with no secret bound, it stays a tunnel the relay does not read (ADR 0010). **Only a tunnel to a host that has a secret bound to it** is inspected, as below: the host must be allowed and the port 443, as for any tunnel.
- **`inspection_required` is no longer answered** by a relay that can inspect. It stays the answer of an egress that cannot.

### The certificate authority of a run

- **The relay makes a certificate authority when it opens,** an ECDSA P-256 key and a certificate valid for one day, and keeps the key in memory only. It is never written, logged or given to the guest.
- **Its certificate reaches the guest's trust.** The core asks the relay for it (`Relay::trust_anchor`), puts it in the world (`World::trust`), and the machine adapter appends it to the trust bundle of the run's image clone before it boots. The image itself is never changed.
- **A certificate for each host** is made by the relay from that authority when the host is first inspected, and kept for the relay's life.

### One inspected request

1. The relay answers the `CONNECT` with `200`, and completes TLS with the guest with the host's certificate. Only HTTP/1.1 is offered.
2. **The server name the guest sent must be the host of the `CONNECT`.** Another name, or none, ends the connection, and the refusal is recorded.
3. The relay reads one request: its head, and a body of the length `Content-Length` gives. A request with a body of another form (`Transfer-Encoding`) is answered `411 Length Required`. The decision is taken on the host, port 443 and the path, as for plain HTTP, and the placeholder is replaced in the `Authorization` header only. The request is sent on with `Connection: close`, so one connection holds one request and one decision.
4. **The relay connects to the address its resolver gives for the host,** and completes TLS with the host, **checking the host's certificate** against the trusted roots (the Mozilla roots of `webpki-roots`) for the host's name. A certificate that does not check is answered `502` inside the guest's TLS, and nothing is sent.
5. The answer is copied back until the host ends it.

### Interface

| Item | Is |
|---|---|
| `Relay::trust_anchor()` | The PEM certificate of the run's authority, or `None` for a relay that does not inspect |
| `World::trust` | The certificate the guest must trust, or `None` |
| `RelayEgress::with_upstream_roots(pem)` | Replaces the trusted roots, for tests with a stand-in host |

### New dependencies

`rustls` 0.23 (with the `ring` provider), `rcgen` (the authority and the hosts' certificates), `webpki-roots` (the roots), `rustls-pki-types`, in `ampoule-relay` only.

### Criteria

Against stand-ins on this machine, with a stand-in host whose certificate a test authority signed:
- A request to a bound host over inspected HTTPS reaches the host with the real value in `Authorization`, the answer comes back, and the decision records port 443, the path and one substitution.
- A server name that is not the host's is refused, and the host is not contacted.
- A host whose certificate does not check gets nothing, and the guest gets `502`.
- A request with a chunked body gets `411`.
- A host with no secret is still a tunnel, not inspected.
- An `https://` URL sent to the proxy is fetched over checked TLS, with the placeholder replaced; one for a host not allowed or another port is refused; one whose host's certificate does not check gets `502`.
- On a Mac with libkrun (opt-in): a command in the guest fetches an HTTPS address of a bound host with `wget`, and the stand-in sees the real value (the `https://` form).
- **Not verified in a guest:** the `CONNECT` inspection with the run's authority in the guest's trust bundle. The images have no client that sends `CONNECT` and checks a certificate (no curl, no `openssl`); the relay's tests play that client with rustls, and a unit test checks the bundle is written.

## Consequences

**Positive**
- A command can use a token with an HTTPS host, and the token never enters the guest.
- The checks of ADR 0004 hold: the name, the certificate, the address.

**Negative**
- The relay reads the inspected traffic: for a bound host, it sees the request and the answer.
- One request for each connection, and no chunked request bodies.
- `ring`'s provider has no post-quantum key exchange, which rustls marks as deprecated; it is used because it builds with no C toolchain beyond Rust's on every system the project checks, unlike `aws-lc-rs`.
- Four new dependencies, with cryptography, in the relay.
- The guest trusts the run's authority for every name while the run lasts; only the relay holds its key.

## Alternatives considered

- **Inspect every HTTPS connection.** The relay would read traffic it does not need to. Rejected: only bound hosts.
- **An authority kept across runs, on disk.** A key to protect, and one that outlives the run. Rejected.
- **Give the guest the certificate through a grant.** The bundle has to hold it for clients to use it. Rejected: the image clone is the run's own.
- **The system's roots for the host's certificate.** Platform code for each system. Rejected for now; `webpki-roots` is the same on every system.

## Open questions

- **Chunked request bodies** and several requests on one connection, if a client needs them.
- **The system's roots,** for a user behind a proxy of their own.
- **A guest test of the `CONNECT` inspection,** once an image has a client that uses it (curl, or cargo in the `rust` image against a stand-in registry).

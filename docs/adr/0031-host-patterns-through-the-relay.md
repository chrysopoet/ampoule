---
number: 0031
title: "Host patterns through the relay: a name or a suffix such as `*.github.com`, with private addresses refused"
type: piece
status: Approved
date: 2026-12-05
amends: [0002, 0003, 0008]
needs: [0002, 0003, 0008, 0023]
---
# ADR 0031: Host patterns through the relay: a name or a suffix such as `*.github.com`, with private addresses refused

Approved by the owner on 2026-12-05, with the any-host `*` removed: only names and suffix patterns remain. [ADR 0032](0032-any-host-pattern.md) amends it to allow `*`, which the user writes in the policy.

## Context

A command that fetches dependencies or calls an API needs hosts it cannot name in advance, and the policy's `hosts` list can only name them one by one. The guest has no network device ([ADR 0002](0002-the-sandbox-mechanism.md)), so every outside request goes through the relay, which allows a host only when the policy names it ([ADR 0003](0003-the-command-sandbox.md), [ADR 0008](0008-https-through-the-relay.md)). The default policy names no host ([ADR 0023](0023-the-default-policy.md)).

A suffix pattern lets a command reach the hosts of a known service without listing each one, such as the subdomains of a registry. The relay must not resolve names outside those patterns, or it would also reach the host's own network: the LAN, the loopback and link-local addresses, and cloud metadata.

## Decision

- **A policy's `hosts` entry takes two forms:**
  - a name, such as `api.github.com`, which allows that host only;
  - a suffix pattern, such as `*.github.com`, which allows every host under it at any depth (`api.github.com`, `a.b.github.com`), but not `github.com` itself, which must be named too.
- **There is no any-host entry.** `*` alone is refused as `policy_invalid`.
- **Matching is by whole labels:** `*.github.com` does not match `evilgithub.com`. The `*` is only ever the whole first label of a pattern. Anywhere else (`api.*.com`, `*x.com`, `foo.*`) it is refused as `policy_invalid`.
- **Patterns cover HTTP on port 80 and HTTPS as a tunnel on port 443** ([ADR 0008](0008-https-through-the-relay.md)), as the named hosts do. A `CONNECT` to another port is still refused.
- **Private and special addresses are always refused:** loopback, `10/8`, `172.16/12`, `192.168/16`, link-local (`169.254/16`, `fe80::/10`), unique local (`fc00::/7`), the unspecified address, and the host's own addresses. The check is made on every address a name resolves to, and on an address written as a host, so a name that resolves to a private address, or a DNS rebinding answer, is refused as `egress_denied`.
- **Secrets name hosts one by one.** A secret binding that names a pattern is refused as `policy_invalid`, because every subdomain would receive the secret. A request to a host allowed only by a pattern gets no substitution.
- **Each decision is in the receipt** with the host, the address it connected to, and the entry that allowed it (the name or the pattern).
- **The default policy is unchanged:** no host.

### Criteria

| Criterion | How it is checked |
|---|---|
| A suffix pattern allows a host under it, at any depth, and not the bare suffix | Unit tests: `*.github.com` allows `api.github.com` and `a.b.github.com`, refuses `github.com` and `evilgithub.com` |
| A pattern allows a public HTTP host and a public HTTPS host | An integration test with a fake resolver and a local server on a public-looking address |
| Private and special addresses are refused under a pattern | A table test: each range above, as a literal and as a resolved address, is `egress_denied` and nothing is connected |
| A name that resolves to a private address is refused | A test with a fake resolver that answers `127.0.0.1` for a public name |
| `*` alone, a misplaced `*`, and a secret bound to a pattern are refused | Unit tests on the policy parser, with `policy_invalid` |
| A named-host policy behaves as before | The existing relay and egress tests pass unchanged |
| The receipt shows the entry that allowed each host | A receipt snapshot test |

## Consequences

- A command can fetch from the hosts its policy names or matches, and the guest still has no network device, no raw TCP or UDP, and no path to the host's network.
- **The residual risk of a public host that forwards.** A host matched by a pattern can act as a proxy: it accepts a request and sends it on to a destination the relay never sees. The relay only checks the host it connects to, and that cannot be changed from outside the host.
  - Inside an HTTPS tunnel the request and its target are encrypted. Inspecting them would need the guest to trust a certificate authority, would break pinned TLS, and still would not show a proxy's onward target.
  - The relay itself is not the problem: it connects only to the host named in the request, and does not forward absolute-form request targets.
  - The onward destination is reached from the public host's network, not from the user's. On a home Mac that is the public internet, not the LAN.
  - What remains: (a) the receipt cannot show the onward destination; (b) a host under a pattern can carry data out; (c) a service that trusts its callers by address, and is reached through a public proxy, sees the proxy's address.
- **How the risk is reduced, not removed:**
  1. Named hosts and patterns for known registries and APIs only. The owner chooses the list.
  2. Secrets never go to a pattern (above), so a proxy cannot receive a credential under a grant it does not have.
  3. The receipt records which entry allowed each host, so a review can see the grant behind each request.
- A host that is public but reached by a relay of its own (a proxy or storage behind a name) can reach what that host allows, as [ADR 0008](0008-https-through-the-relay.md) already says. A pattern makes every host under it a candidate for that.

## Alternatives considered

- **An any-host entry, `*`.** Removed by the owner on 2026-12-05. It would let a command reach any public host, with the same residual risk as a pattern but for every host, and no list of hosts to review.
- **A network device with NAT.** Rejected: it removes the start check and the receipt's coverage, and reaches the LAN. See the conversation of 2026-12-05 and [ADR 0002](0002-the-sandbox-mechanism.md).
- **Open by default with no policy.** Rejected: it breaks deny by default, which the Security principle requires.
- **Inspecting inside tunnels to see onward targets.** Rejected: it needs the guest to trust a certificate authority, breaks pinned TLS, and still cannot see a proxy's own forwarding.
- **Blocking known open proxies.** Rejected for now: no list is complete or kept current, and a block list would look like a defence it does not give.

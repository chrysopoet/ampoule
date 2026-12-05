---
number: 0010
title: "HTTPS through the relay: a tunnel for hosts without secrets, and no secret over a connection the relay cannot read"
type: decision
status: Approved
date: 2026-12-05
amends: [0004]
needs: [0004, 0005, 0007]
---
# ADR 0010: HTTPS through the relay: a tunnel for hosts without secrets, and no secret over a connection the relay cannot read

## Context

[ADR 0004](0004-the-sandbox-mechanism.md) carries a guest's network through the relay, and says HTTPS is not decided there. The relay carries plain HTTP only, so a command that fetches dependencies over HTTPS (`cargo`, `npm`, `pip`) cannot reach its hosts from a sandbox. That blocks the command's most useful work.

Two ways to carry HTTPS were considered:

- **Tunnel.** The client asks for a `CONNECT` to a host and port. The relay checks the host against the policy, connects to it, and copies bytes both ways. The relay does not read the encrypted traffic, so it cannot see a placeholder or substitute a secret. The host is still checked, because the relay chooses where the connection goes. The guest's TLS is verified by the guest against the host's certificate, as it is without a sandbox.
- **Inspection.** The relay terminates TLS with a certificate authority made for the run, which the guest must trust. It can then read the request and substitute a placeholder, and it re-encrypts to the host with the host's certificate checked. The relay must check the server name, the host's certificate, and the address it connects to. This needs a TLS library, a certificate generator, and a trust store in the guest image. It is the larger piece, and ADR 0004 lists its checks.

The first step is the tunnel. It gives the most useful work for the least risk, and inspection can follow as its own piece, once the policy and the image are ready for a trust store.

## Decision

- **The relay carries HTTPS as a tunnel.** A `CONNECT host:port` request is checked like any request: the host must be in the policy's `hosts`, and the port must be `443`. A host the policy does not allow is refused with `403` and `egress_denied`, and nothing is connected, as for plain HTTP. An allowed host is connected to at the address the relay's resolver gives (`host:port`), and the answer is `200 Connection Established`. Then bytes are copied both ways until either side ends.
- **The relay never reads the traffic of a tunnel.** It records the decision, the host, the port and the times. It does not substitute, log or inspect the bytes.
- **No secret goes over a tunnel.** A host that has a secret bound to it in the policy is refused on `CONNECT` with `403` and `inspection_required`, because the relay cannot substitute the secret there. The rule fails loudly, so a command that needs a token gets an answer that says why, instead of sending a placeholder that a host rejects. The refusal is a decision, recorded like any other; the policy itself stays valid.
- **A `CONNECT` to a port other than `443` is refused** with `403` and `egress_denied`, and the body names the port. Plain HTTP keeps port `80`. The policy names hosts, not ports.
- **Inspection is the next piece.** When a secret must reach an HTTPS host, the relay terminates TLS with a per-run certificate authority that the guest trusts. The key of that authority never enters the guest. That piece has its own ADR, with the checks ADR 0004 names: the server name, the certificate of the host, and the address connected to.
- **The guest reaches HTTPS through the same forwarder** as plain HTTP. The runner sets `HTTPS_PROXY` and `https_proxy` beside `HTTP_PROXY`, so clients send `CONNECT` to the agent's loopback port.
- **No new dependency.** The tunnel uses the standard library, as the relay does now.

### Criteria

- **Behaviour:** an allowed `CONNECT` to a `443` host reaches the host, and the bytes come back unchanged; a host not allowed is refused and not contacted; a port other than `443` is refused; a host with a secret bound is refused with `inspection_required` and not contacted; the decisions record host, port and allowed, and no byte of the tunnel. These are tested against a stand-in server on this machine, as the relay's tests are now.
- **Real machine (opt-in):** a command in a guest fetches an allowed HTTPS address through the relay with a client that is in the image, and a refused host fails. The image must carry the client; if it does not, that is a change to the image's build with its own pin (ADR 0006).
- **Platforms:** the tunnel is Unix only, as the relay is.

## Consequences

**Positive**
- Commands can fetch dependencies over HTTPS from allowed hosts, without any change to the guest's trust store.
- The core rule (a secret reaches only hosts the relay can read) is simple to state, test and explain, and it fails loudly.
- No new dependency and no certificate authority to protect in this step.

**Negative**
- A secret cannot be sent to an HTTPS host until inspection is decided. A token for a registry that only speaks HTTPS is unusable in this step.
- The relay sees the host name and port of a tunnel, not the requests inside it, so the receipt records connections, not requests.
- A tunnel to an allowed host that relays to other hosts (a proxy or a storage host behind a name) can reach what that host allows. The policy's host list is the trust boundary for this, and the owner decides what goes in it.

## Alternatives considered

- **Inspection first.** It would allow secrets over HTTPS from the start. Rejected for this step: it needs a TLS library, a certificate generator, and a trust store in the image, all new, and the tunnel gives most of the value without them.
- **Tunnel without the secret refusal.** The placeholder would go to the host unchanged, and the host would refuse the request with a message that does not name the cause. Rejected: failing loudly is the rule.
- **Check the server name in the TLS hello.** The relay would read the first bytes of the tunnel to compare the server name with the host. Rejected for this step: the destination is already the host the policy named, so the check adds no safety, and it reads traffic the relay does not need to read.
- **Allow every port of an allowed host.** Rejected: a port is a service, and the policy does not name services.

## Open questions

- **Inspection:** whether and how the relay terminates TLS for secret-bound hosts (its own ADR; ADR 0004 names the checks).
- **Certificate authority:** where the image's trust store comes from, and how the guest trusts the run's authority, when inspection is decided.
- **Client in the image:** which HTTPS client the image carries for the real-machine test. A client added to the image is pinned as ADR 0006 says.

---
number: 0037
title: "A host port as a grant: a loopback port of the host, reached from the guest's own loopback"
type: piece
status: Approved
date: 2026-12-05
amends: [0005, 0019]
needs: [0005, 0013, 0019, 0036]
---
# ADR 0037: A host port as a grant: a loopback port of the host, reached from the guest's own loopback

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 12 is [ADR 0023](0023-less-friction-for-an-agent-loop.md) N5, moved up for W2's first model, which the owner chose to be a local model: a policy may name a port on the host's loopback, such as a model server or a development database, which the guest reaches over its connection to the host. Nothing on the host's loopback is reachable without it.

Today (2026-12-05): the guest has no network device ([ADR 0004](0004-the-sandbox-mechanism.md)); it reaches the host only over vsock: the agent's port (5000) and the relay (6000), which carries HTTP and HTTPS to allowed hosts ([ADR 0005](0005-the-command-sandbox.md)). libkrun maps a vsock port the guest connects to onto a Unix socket of the host, which is how the relay is reached.

## Decision

- **`ports = ["127.0.0.1:11434"]` in the policy:** loopback ports of the host, as `127.0.0.1:PORT`. Another address, port 0, a port named twice, and 8080 (the guest's own proxy port, ADR 0005) are refused as `policy_invalid`.
- **The host side is the egress adapter's:** for each port, `Egress::open_port` opens a link, a Unix socket whose every connection it carries, byte for byte, to that port on the host's `127.0.0.1`. The core decides which ports; the adapter only carries. The link closes with the run.
- **The guest side:** the runner maps vsock port 65536 + PORT to the link, and the agent listens on the guest's `127.0.0.1:PORT` and carries each connection there, so a program in the guest uses the same address it would on the host. `no_proxy` names `127.0.0.1` and `localhost`, so HTTP clients go straight to it, not through the relay. BusyBox's `wget` does not read `no_proxy`, and needs `-Y off`.
- **The receipt names the ports** (`ports`). Its signed header becomes `ampoule-receipt-5`.
- **A port is a grant of everything that listens there:** a database's port is its data, as ADR 0023 says. The policy is where the user writes it, and only the user.

### Criteria

| Criterion | How it is checked |
|---|---|
| Bytes reach the host port through a link and come back | The egress contract, for the fake and the relay |
| A program in the guest reaches a granted host port at `127.0.0.1:PORT`, and a port not granted is not reachable | A real-VM test with a server on the host |
| A port of another address, 0, twice, or 8080 is refused | Policy tests |

Checked on 2026-12-05: the contract case passes for the fake and the relay; on a real guest a server on the host's `127.0.0.1` answered at the guest's `127.0.0.1` and the same port, a port not granted did not, and the receipt named the port. The property test of the policy found the first `ports` pattern of the schema accepting `127.0.0.1:65536`, which the parser refuses; the pattern is exact now. It also showed that ADR 0033's `toolchains` had never reached the generated documents; they are in them now.

**Not verified:** Linux and Windows hosts.

## Consequences

**Positive**
- An agent in the guest uses a local model server on the host by its usual address, with no secret and no network device.

**Negative**
- Every connection to a granted port is carried, whatever its protocol: the relay's per-request decisions do not apply to it.
- The agent changes, so the image does: `b14e0c6c`, fetched from the release `image-b14e0c6c54a8` ([ADR 0035](0035-the-image-fetched-on-first-use.md)).

## Alternatives considered

- **Through the relay, as HTTP to `localhost`.** Rejected: only HTTP would pass, and a database is not HTTP; the relay refuses the host's loopback by design.
- **A guest port number other than the host's.** Rejected: one address on both sides is what a program's configuration already says.

## Open questions

- None for this piece.

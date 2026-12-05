---
number: 0037
title: "The guest's proxy port: 27631 by default, set by the policy's proxy_port, given to the guest at boot"
type: piece
status: Approved
date: 2026-12-06
amends: [0005, 0007, 0034]
needs: [0005, 0012, 0034]
---
# ADR 0037: The guest's proxy port: 27631 by default, set by the policy's proxy_port, given to the guest at boot

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options. The owner asked on 2026-12-06 for the port to move off 8080 and to be easy to change.

## Context

The agent in the guest accepts the guest's HTTP and HTTPS requests on a loopback port and carries them to the relay ([ADR 0005](0005-the-command-sandbox.md)). That port was 8080, a constant built into the agent, so changing it needed a new image. A granted host port is served at the same number on the guest's loopback ([ADR 0034](0034-a-host-port-as-a-grant.md)), so 8080 could not be granted.

8080 is where `mlx_lm.server`, one of the two supported runtimes' servers, listens by default (`mlx_lm/server.py`, read on 2026-12-06), as `llama-server` did until it moved to 9931 in October 2026. It is also a common port for a development server that an agent starts in the guest. The main path of the agent in the guest, a local model on a granted port (plan step 11), would start with a refusal.

## Decision

- **The default is 27631.** It is not in the IANA registry (`/etc/services`, read on 2026-12-06), and is below the ephemeral ranges of Linux (32768 and up) and macOS (49152 and up), so an outgoing connection never takes it. It is one constant in the core, `ampoule_sandbox::DEFAULT_PROXY_PORT`.
- **A policy may set it:** `proxy_port = 3128`, any port from 1 to 65535. Without it, the default. The default policy ([ADR 0026](0026-the-default-policy.md)) has the default.
- **A granted port may be anything but the proxy port:** `ports` naming the policy's proxy port, the default one when it sets none, is refused as `policy_invalid`, as 8080 was. 8080 itself is now an ordinary port to grant.
- **The guest is told at boot.** The runner takes `--proxy-port N` and gives the agent `AMPOULE_PROXY_PORT=N`, in place of `AMPOULE_RELAY=1`; commands get `HTTP_PROXY` and the others with that port. The agent holds no port number, so changing the default or a policy's port needs no new image. The image changes once, for this.
- **The core carries it:** `Request::proxy_port` and `World::proxy_port`, checked by `World::validate`; the adapter only passes it on.
- **The schema** describes `proxy_port`, and refuses the default port in `ports` when `proxy_port` is absent. A `ports` entry equal to a `proxy_port` that the file sets is refused by the parser, like two grants at one guest path, a rule between two fields that the schema does not state.

### Criteria

| Criterion | How it is checked |
|---|---|
| The default, a set port, and a granted port equal to either are read and refused as above | Policy tests and the property test |
| A command in a guest reaches the relay through a set proxy port, and is told it in `HTTP_PROXY`; a server in the guest may listen on 8080 | Real-VM tests |
| The runner's command line carries the port and refuses one that is not a port | Runner tests |

Checked on 2026-12-06: the policy, property, World and runner tests pass; on a real guest a command was given `http://127.0.0.1:3128` and tunnelled through it to an allowed host and was refused for another, and a server in the guest listened on 8080 beside a granted host port. The image is `3aeb9e5a`, its archive `7749c8d6…`, to be published as the release `image-3aeb9e5a7d09`.

**Not verified:** Linux and Windows hosts.

## Consequences

**Positive**
- A local model server on its default port is granted as it is.
- Changing the port is a policy line, or one constant, never an image.

**Negative**
- One more key in the policy, which almost no one needs to write.
- The agent changes, so the image does, and its release is to be published with the new digest ([ADR 0032](0032-the-image-fetched-on-first-use.md)).

## Alternatives considered

- **Another fixed port, built into the agent.** Rejected: the next clash needs a new image again.
- **A flag and `AMPOULE_PROXY_PORT` on the host's command.** Rejected: the clash belongs to a project (its granted ports, its development server), which the policy describes; a flag would be a second place the guest's world is written.
- **A port chosen per run, away from every granted port.** Rejected: it cannot see a server the agent will start in the guest, and a port that moves between runs is harder to read in a log. The fixed default with an override is as simple and predictable.
- **Recording the port in the receipt.** Not taken: it is an address inside the guest, not a grant; the receipt keeps the grants.

## Open questions

- None for this piece.

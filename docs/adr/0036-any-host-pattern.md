---
number: 0036
title: "An any-host pattern, `*`, that a user may write in the policy"
type: piece
status: Approved
date: 2026-12-05
amends: [0035]
needs: [0004, 0005, 0010, 0026, 0027, 0035]
---
# ADR 0036: An any-host pattern, `*`, that a user may write in the policy

Approved by the owner on 2026-12-05: "it will be up to an user to take the risk if they want." This amends [ADR 0035](0035-host-patterns-through-the-relay.md), which removed `*` as an entry. Every other decision of 0035 stands.

## Context

A command that fetches from many hosts, or calls an API whose hosts it cannot know in advance, needs a host list that no list of names or suffixes can give. [ADR 0035](0035-host-patterns-through-the-relay.md) kept names and suffix patterns only. The owner decided that a user may grant every public host, and takes the risk of that grant.

## Decision

- **`hosts = ["*"]` allows every host.** It is an entry of the policy's `hosts`, as a name or a suffix pattern is. It allows the same protocols and ports: HTTP on port 80, and HTTPS as a tunnel on port 443 ([ADR 0010](0010-https-through-the-relay.md)). Another port is refused.
- **Only the user grants it, in the policy file.** ampoule does not add `*` by itself: the default policy names no host ([ADR 0026](0026-the-default-policy.md)), and no flag or environment variable grants it. A command never waits for a confirmation ([ADR 0027](0027-a-command-never-waits-for-input.md)).
- **Private and special addresses are still refused,** as [ADR 0035](0035-host-patterns-through-the-relay.md) says. `*` grants names, not the host's own network.
- **A secret is never bound to `*`,** as it is never bound to a pattern. A binding names hosts one by one.
- **The receipt shows the grant.** The policy's hosts in the receipt include `*`, and each decision it allowed names `*` as the entry that allowed it.
- **`*` combines with the other entries.** Next to them it allows what they allow, and every other host too.

## Consequences

- A command can reach any public HTTP or HTTPS host. The guest still has no network device, no raw TCP or UDP, and no path to the host's network.
- The residual risks of [ADR 0035](0035-host-patterns-through-the-relay.md) now apply to every host the user has not named: a host can forward a request to a destination the relay never sees, a host can carry data out under the grant, and the receipt cannot show an onward destination. The user who writes `*` accepts these risks.
- Review is by the receipt, not by a list: the receipt names `*` wherever it allowed a host.

### Criteria

| Criterion | How it is checked |
|---|---|
| `*` is a valid entry, alone and with others; a secret bound to `*` is refused | Unit tests on the rule and the policy parser |
| `*` allows a public HTTP host and a public HTTPS host, and names `*` as the entry | Relay tests with a local resolver and a stand-in server |
| `*` refuses a private address and a port other than 80 and 443 | Relay tests with the product's resolver |
| The receipt names `*` in its hosts and as `allowed_by` | The pinned receipt bytes and a relay test |

## Alternatives considered

- **Keep `*` refused, as [ADR 0035](0035-host-patterns-through-the-relay.md) first set it.** Superseded by the owner's decision above.
- **A flag or an environment variable for `*`.** Rejected: a grant is written once, in the policy file, so a grant is never made somewhere a review does not look.
- **A confirmation before a run that uses `*`.** Rejected: a command never waits for input ([ADR 0027](0027-a-command-never-waits-for-input.md)). The receipt is the record.
- **A network device with NAT for `*`.** Rejected, as in [ADR 0035](0035-host-patterns-through-the-relay.md): it removes the start check and the receipt's coverage.

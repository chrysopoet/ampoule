---
number: 0073
title: "The relay and the network rules move to spile; ampoule keeps the Egress port and the host links"
type: piece
status: Approved
date: 2026-12-09
amends: [0003, 0008, 0017, 0025, 0031, 0032]
needs: [0003, 0008, 0017, 0025, 0030, 0031, 0032, 0047, 0053]
---
# ADR 0073: The relay and the network rules move to spile; ampoule keeps the Egress port and the host links

Approved by the owner on 2026-12-09.

## Context

ampoule's network crossing has two parts:
- **the rules** in the core: [ADR 0003](0003-the-command-sandbox.md), with the policy line of [ADR 0025](0025-a-denial-names-the-policy-line.md), and the patterns and private addresses of ADRs [0031](0031-host-patterns-through-the-relay.md) and [0032](0032-any-host-pattern.md);
- **the relay** that enforces them: `ampoule-relay`, with HTTPS through it ([ADR 0008](0008-https-through-the-relay.md)) and inspection ([ADR 0017](0017-https-inspection.md)).

The relay's crate also carries the links to a granted host port ([ADR 0030](0030-a-host-port-as-a-grant.md)) and host socket ([ADR 0047](0047-a-host-socket-as-a-grant.md)).

The chrysopoet organisation's ADR 0003 makes the relay **spile**, a product of its own. spile ADR 0001 makes the move its first step, and spile ADR 0002 decides what moves:
- the rules, as spile's core;
- the relay, as `spile-relay`.

The port and socket links stay in ampoule, and the caller gives the placeholder's prefix. The criterion is this repository's: its tests that use the relay pass unchanged after the switch. [ADR 0053](0053-the-supervisor-moves-to-sequester.md) and [ADR 0072](0072-receipts-signed-through-touchmark.md) are moves of the same kind.

spile ADR 0001 named ADRs 0033 and 0050 among those to amend. Read again, they decide code that stays here:
- 0033, the guest's proxy port;
- 0050, a write carried at once, which is the host links'.

This ADR amends 0003 and 0025 instead, whose rules move.

## Decision

- **The network rules are spile's.**
  - `ampoule-sandbox` depends on `spile`, a core that depends on nothing, as it depends on sequester's.
  - It gives spile's types under their current names: `EgressRules` is spile's `Rules`, with `Host`, `HostRule`, `Secret`, `SecretBinding`, `Decision`, `Tunnel`, `is_public`, `PLAIN_PORT` and `TUNNEL_PORT`.
  - Its own copy of the rules and their tests are deleted.
- **spile's errors map to ampoule's,** in one `From` implementation in the core, by their identity:
  - `BadHost`, `BadSecretName`, `SecretEmpty` and `BindingOutsideHosts` become `policy_invalid`, with the same `PolicyProblem`;
  - `SecretMissing` becomes `secret_missing`.

  The codes and the messages do not change.
- **The placeholder keeps its form.**
  - `ampoule-sandbox` holds `PLACEHOLDER_PREFIX`, `ampoule-placeholder-`.
  - `placeholder_for` writes with it.
  - The relay is made with it.
- **What `ampoule-sandbox` keeps:** the `Egress`, `Relay` and `PortLink` ports, `HostSocket`, `DEFAULT_PROXY_PORT` and `egress_failed`.
- **`ampoule-relay` becomes a thin adapter of the `Egress` port.**
  - `open` opens a spile relay and gives it as a `Relay`.
  - A relay that cannot listen is `egress_failed`, as today.
  - `open_port` and `open_socket` keep their code, the host links of ADRs 0030, 0047 and 0050.
  - Its constructors and its `test-stand-ins` feature keep their names, so `ampoule-vm`, `ampoule-krun`, the consumer and their tests do not change.
- **The dependencies:**
  - `ampoule-sandbox` takes `spile`;
  - `ampoule-relay` takes `spile-relay`, and spile's types through the core, through path dependencies while both are developed side by side, and a git tag once spile is stable;
  - the relay's TLS crates leave `ampoule-relay`'s manifest and come in through `spile-relay`, at the same versions. `ampoule-download` and `ampoule-krun` keep their own.
- **The dependency test** allows `spile` in `ampoule-sandbox`, `ampoule-relay` and the crates that already depend on the core, and `spile-relay` in `ampoule-relay` only.
- **Nothing a user sees changes, except one name:**
  - the policy, the refusal bodies, the receipt, the placeholder, the commands and the schema stay as they are;
  - the codes and the messages stay as they are;
  - the run's HTTPS authority, which a guest trusts, is named `spile run authority`, as spile's code names no caller.
- **Two signatures of the core change:** `EgressRules::substitute` takes the placeholder's prefix, and `Host::new`, `HostRule::new`, `Secret::new` and `EgressRules::new` return spile's error, which converts to the core's with the same codes.

### How it is checked

- **First, the relay's tests here are run unchanged** against spile through the adapter: `tests/relay.rs`, `tests/inspect.rs`, `tests/hosts.rs` and `tests/contract.rs`. The first three then move to spile with the code (spile ADR 0002). `tests/contract.rs` stays here: it runs the `Egress` contract on the adapter.
- **The workspace's other tests pass unchanged,** the policy's refusal tests and the consumer included.
- **The dependency test,** with the new rows.
- **One real run in a microVM** with a policy that allows a host and refuses another, read from its receipt.
- **`crosscheck`** before the push.

## Consequences

**Positive**
- The relay and the rules have one home, and ampoule keeps one matcher, spile's.
- The core keeps only what is the sandbox's own: its ports, the host links and the guest's proxy port.

**Negative**
- ampoule builds with spile checked out beside it, as with sequester and touchmark.
- spile is public before ampoule.
- A change to a rule type is now a change in spile.

## Alternatives considered

- **Keep the rules in the core, and let spile copy them.** Two matchers until spile's step 2. Rejected by the owner.
- **Move the host links to spile.** The crossing of a host port is the sandbox's decision, and has no use in spile alone. Rejected by the owner.
- **Take spile's placeholder form.** A guest would see a new form. Rejected by the owner.

## Open questions

None.

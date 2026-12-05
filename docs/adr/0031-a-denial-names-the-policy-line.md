---
number: 0031
title: "A denial names the policy line to add"
type: piece
status: Approved
date: 2026-12-05
amends: [0005, 0010, 0027]
needs: [0005, 0010, 0020, 0027]
---
# ADR 0031: A denial names the policy line to add

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 6 is one rule for a denied host or folder: the error carries the policy line to add ([ADR 0023](0023-less-friction-for-an-agent-loop.md) N3 without a terminal, and O2).

Today (read 2026-12-05): a request to a host the policy does not allow is answered `403` with `{"code":"egress_denied","host":"…"}`, and the receipt records the decision. The user learns which line to write only by reading the receipt and the policy's schema.

O2 is a read of a host folder the policy does not grant. In the guest such a folder does not exist at all: the guest sees only `/work` and its grants, and has no host paths to fail on. A command that fails because it wanted `~/.cargo/config` fails with "not found", like a command that wanted a file nobody has.

## Decision

- **A denied host's answer names the line.** The relay's `403` body for a host the policy does not allow is `{"code":"egress_denied","host":"H","policy_line":"hosts = [\"A\", \"H\"]"}`: the policy's `hosts` line with the host added, which the user puts in place of theirs. For a refusal that a host line cannot fix (a port other than 443, a `Host` header that is not the tunnel's) `policy_line` is `null`. The core makes the line (`EgressRules::hosts_line`), so every relay gives the same.
- **The command says it after the command.** `vm session`'s `exited` event and `vm run --json`'s document carry `policy_line`: the line with every host that command refused added, or `null`. The `finished` event carries it for the whole session. `vm run` without `--json` says it on standard error. A library caller gets the hosts from `EgressRules::refused_hosts` over the run's decisions.
- **O2 is not built.** The guest cannot see host paths, so ampoule cannot tell a missing grant from a missing file without guessing, and the coding style principles forbid acting on a guess. A grant is written before the run; `policy suggest` ([ADR 0026](0026-one-list-of-what-comes-next.md) item 16) is where grants are proposed from the project.

### Criteria

| Criterion | How it is checked |
|---|---|
| The `403` body names the line with the host added, and `null` for a refusal a line cannot fix | The egress contract, for the fake and the relay |
| A session's `exited` event and a run's document carry the line for the hosts its command refused | A real-VM CLI test with a request to a host not allowed |
| The line, put in the policy, lets the next run reach the host | The same test, run again with the line |

**Not verified:** Linux and Windows behaviour, as for ADR 0027.

## Consequences

**Positive**
- A denial says how to allow it, in the guest (for an agent that reads the `403`) and on the host (for the user).
- The user stays the one who writes the policy: nothing is granted by answering a denial.

**Negative**
- A denied folder still fails as "not found" in the guest.

## Alternatives considered

- **Watching the guest's failed opens to find wanted host folders** (fanotify, a library preloaded into commands). Rejected: fanotify does not report a file that is not found, and a preloaded library misses static programs; both would still guess which path was a host's.
- **Only the host name, without the line.** Rejected: the user then has to merge it into the policy's list by hand; the line is the merge.
- **Allowing the host for the rest of the session.** Rejected here: that is the question of N3 on a terminal, item 19, as a JSON-lines event.

## Open questions

- None for this piece.

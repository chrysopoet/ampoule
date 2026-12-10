---
number: 0077
title: "Policy paths are absolute by the policy's own rule on every system, not by the host's"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0007, 0025]
---
# ADR 0077: Policy paths are absolute by the policy's own rule on every system, not by the host's
Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options, after it was built and verified.

## Context

A policy names folders, files and sockets by path. `expand` in `ampoule-policy` accepted a path only when `Path::is_absolute()` said so. On Windows that test needs a drive letter, so `/data/cache`, which the policy means as an absolute folder, was refused as `BadGrantPath`. Under Wine this fails about 15 tests (diagnosis batch: `/tmp/amp-win-1.log`, baseline 339 passed, 70 failed). The compatibility principles require one behaviour on every system, so a policy file must mean the same on each.

## Decision

1. A policy path is absolute when it begins with `/`, when it begins with `~/` (the home folder), or, on every system, when it begins with a drive letter and `:` followed by `\` or `/` (`C:\data`, `C:/data`). The rule reads the text, not the host, so it gives the same answer everywhere.
2. A relative path (`vendor`, `./x`) is still refused as `BadGrantPath`, on every system.
3. Native sandboxes, which are Unix-only today (ADR 0003), keep their own check in `ampoule-sandbox`. This ADR changes only the policy's reading.

## Consequences

- Policy files that parse on macOS also parse on Windows, with the same meaning.
- A Windows drive path is accepted by the policy. Whether a Windows sandbox can enforce it is decided when a Windows sandbox exists, not here.

### Criteria and what is verified

- A test fails before the change and passes after it under Wine: `a_relative_grant_folder_is_refused` family plus `an_absolute_policy_path_is_accepted_on_every_system` (`/data/cache`, `C:\data`, `~/x`) and `a_relative_policy_path_is_refused_on_every_system` (`data/cache`, `C:data`).
- Not verified: how a real Windows sandbox would enforce a drive path. That needs a Windows sandbox, which does not exist yet.

## Alternatives considered

- **Keep `is_absolute()` and skip the tests on Windows.** Rejected: it hides a real difference the principles forbid.
- **Accept only `/`-rooted paths on every system.** Rejected: a Windows user could not name a drive folder, which the policy format is for.

## Open questions

None.

### Amendment, 2026-12-10: one rule for every path the product reads as absolute

The rule is one function, `ampoule_sandbox::is_absolute_text`, and every check that asks whether a path given by a caller or a policy is absolute uses it: the policy's folders and files, a socket's path, the sandbox's own grant checks, a pack's absolute links (ADR 0080), and the contract test that asks for a socket path. `Path::is_absolute` is not used for these, because it gives the host's answer, not the product's.

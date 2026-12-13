+++
id = "93kw"
title = "Policy paths are absolute on every system"
date = 2026-12-10
needs = ["cz6e"]
amends = []
supersedes = []

[[claims]]
id = "c1"
text = "An absolute policy path is accepted on every system"
check = "test crates/ampoule-policy/tests/policy.rs::an_absolute_policy_path_is_accepted_on_every_system"

[[claims]]
id = "c2"
text = "A relative policy path is refused on every system"
check = "test crates/ampoule-policy/tests/policy.rs::a_relative_policy_path_is_refused_on_every_system"
+++
# ADR 93kw: Policy paths are absolute on every system

## Context

A policy names folders, files and sockets by path. `expand` in `ampoule-policy` accepted a path only when `Path::is_absolute()` said so. On Windows that test needs a drive letter, so `/data/cache`, which the policy means as an absolute folder, was refused as `BadGrantPath`. Under Wine this fails about 15 tests (diagnosis batch: `/tmp/amp-win-1.log`, baseline 339 passed, 70 failed). The compatibility principles require one behaviour on every system, so a policy file must mean the same on each.

## Decision

1. A policy path is absolute when it begins with `/`, when it begins with `~/` (the home folder), or, on every system, when it begins with a drive letter and `:` followed by `\` or `/` (`C:\data`, `C:/data`). The rule reads the text, not the host, so it gives the same answer everywhere.
2. A relative path (`vendor`, `./x`) is still refused as `BadGrantPath`, on every system.
3. Native sandboxes, which are Unix-only today (ADR cz6e), keep their own check in `ampoule-sandbox`. This ADR changes only the policy's reading.

## Consequences

- Policy files that parse on macOS also parse on Windows, with the same meaning.
- A Windows drive path is accepted by the policy. Whether a Windows sandbox can enforce it is decided when a Windows sandbox exists, not here.

### Criteria and what is verified

- A test fails before the change and passes after it under Wine: `a_relative_grant_folder_is_refused` family plus `an_absolute_policy_path_is_accepted_on_every_system` (`/data/cache`, `C:\data`, `~/x`) and `a_relative_policy_path_is_refused_on_every_system` (`data/cache`, `C:data`).
- Not verified: how a real Windows sandbox would enforce a drive path. That needs a Windows sandbox, which does not exist yet.

## Alternatives considered

- **Keep `is_absolute()` and skip the tests on Windows.** Rejected: it hides a real difference the principles forbid.
- **Accept only `/`-rooted paths on every system.** Rejected: a Windows user could not name a drive folder, which the policy format is for.

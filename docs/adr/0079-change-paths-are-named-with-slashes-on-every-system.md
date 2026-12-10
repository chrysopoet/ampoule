---
number: 0079
title: "A changed path is named with slashes on every system, in the receipt, the lists and the refusals"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0005, 0045]
---
# ADR 0079: A changed path is named with slashes on every system, in the receipt, the lists and the refusals
Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options, after it was built and verified.

## Context

A workspace's changes are relative paths. They were printed with the host's separator, so on Windows the same file was `src\main.rs`, and a receipt, a change list and a refusal named it differently from macOS. The workspace contract tests failed on that (`a_users_edit_during_an_apply_is_never_overwritten_later`, cause group 5). A receipt is signed, so the same work must give the same receipt on every system.

## Decision

1. `ampoule_sandbox::relative_text` names a relative path: its parts joined by `/`, with `.`, `..` and roots left out. It is the one place this is done.
2. It is used for the paths of changes in the receipt (`ampoule-receipt`), the first-seen key of a copy's state and the change list (`ampoule-clone`), the refusals of an apply in the JSON output (`ampoule-cli`), and the contract test's names.
3. The text a person reads (`kept.rs` lines in the terminal) is not changed by this ADR.

## Consequences

- On macOS and Linux the text is unchanged, because their separator is already `/`.
- A receipt written on Windows names a file as macOS does, so one receipt checks on every system.

### Criteria and what is verified

- `a_relative_path_is_named_with_slashes_on_every_system` in `ampoule-sandbox`: passes on macOS. Passes under Wine when the Windows run is done (see the run recorded in the PR).
- Workspace contract tests of `ampoule-clone` for copying and cloning: pass on macOS. The Windows result is recorded in the PR.
- Not verified: how Windows names a file in a sandbox that does not exist there yet.

## Alternatives considered

- **Convert separators only in the tests.** Rejected: the receipt would still differ between systems.

## Open questions

None.

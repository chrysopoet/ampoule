---
number: 0081
title: "Policy tests that need a base image, and the tests that need git or a Linux sandbox, are Unix only"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0003, 0076, 0078]
---
# ADR 0081: Policy tests that need a base image, and the tests that need git or a Linux sandbox, are Unix only
Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options, after it was built and verified.

## Context

Under Wine, five more tests fail for three causes that are not in the product code:
- **No base image for Windows.** The policy's default image is pinned per architecture, and no image is pinned for Windows, because the VM sandbox is Unix only ([ADR 0003](0003-the-command-sandbox.md)). A policy on Windows is therefore refused with `sandbox_unsupported`, which is correct. Three tests assume a policy with an image: `the_default_policy_is_the_locks_base_image_and_nothing_else`, `the_proposed_hosts_are_written_out_but_not_allowed`, and the schema property test `the_schema_accepts_exactly_the_files_the_product_accepts` (it reads a policy through the same full check).
- **No `git` in the Wine image.** `the_core_ignores_what_git_ignores` compares the ignore rules with `git`. The crosscheck image has no `git`, and changing the image is a tool change this loop does not make.
- **A Linux sandbox test.** `the_policy_grants_the_program_its_files_its_run_and_nothing_more` (landlock, Linux only, ADR 0015) compares a path written with `/`, which Windows writes with `\`.

## Decision

1. The three policy tests and the git test are compiled only on Unix (`#[cfg(unix)]`). The landlock test is compiled only on Unix.
2. The platform refusal is still tested on every system: a policy whose architecture has no base image refuses with `sandbox_unsupported` on Windows, and the existing refusal test runs there.
3. Nothing about Windows is claimed by these gates. Whether `git`-based ignore rules agree on Windows is not verified until the Windows image has `git` (a crosscheck tool decision for the owner).

## Consequences

- Windows test totals drop by these tests, not by fixes; they are not evidence of Windows passing.
- The schema's agreement with the parser is checked on Unix only. On Windows the parser's syntax checks still run in the other tests.

### Criteria and what is verified

- macOS: all five tests still pass (the same run as the PR).
- Windows (Wine): the five tests do not compile there, and the refusal test runs.

## Alternatives considered

- **Pin a base image for Windows.** Rejected: the image would boot nothing on Windows, which would be a false promise.
- **Install `git` in the Windows image.** Rejected for this loop: a crosscheck image change needs the owner.

## Open questions

None.

### Amendment, 2026-12-10: two more consumer tests and four unpacker tests

`crates/ampoule-consumer/tests/first_policy.rs` and `tests/secrets.rs` need a default policy, and so a base image, and are Unix only for that reason. Four `ampoule-toolchain` unpacker tests that create links are Unix only under ADR 0080 (Wine cannot make the links).

Decision 2, the git test, `crates/ampoule-sandbox/tests/git_agrees.rs`, is Unix only. The Wine test image's `git` (crosscheck's image, `crosscheck-wine:2`, org PR #77) is the Linux program, which Wine cannot run, so the test cannot run on Windows under Wine. A Windows `git.exe` in the image would make it run: that is a change of the test image, for the owner to decide.

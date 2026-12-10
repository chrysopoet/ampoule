---
number: 0076
title: "Tests of the VM and native sandboxes are Unix only; a sandbox's platform is answered before its request"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0003, 0014, 0015, 0029]
---
# ADR 0076: Tests of the VM and native sandboxes are Unix only; a sandbox's platform is answered before its request
Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options, after it was built and verified.

Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options.

## Context

The VM sandbox is Unix only so far ([ADR 0003](0003-the-command-sandbox.md)), and the native sandboxes run in place on macOS and Linux ([ADR 0014](0014-the-engine-sandbox-on-macos.md), [ADR 0015](0015-the-engine-sandbox-on-linux.md)). Ten tests of `ampoule-cli` assume one of them, or run native Unix programs such as `sh`. On a clean `main`, under Wine in crosscheck (2026-12-10), 11 of them fail with exit 3. The failures are not from the change in ADR 0075.

Two causes:

- **Tests that need a sandbox or a shell program** fail on Windows because the sandbox is absent or the program is not a Windows program. Eight of them are in the `toolchain` and `vm` modules, one in `native` for a usage error, and one for a policy error.
- **A native run on Windows reported the wrong reason.** `native run` checked the request before the platform, so a program that Windows could not start was reported as "program not found", not as the sandbox being absent. The test that asks for `sandbox_unsupported` failed for that reason. The `XDG_RUNTIME_DIR` line in the Wine output is Wine's own start-up message, not a cause.

## Decision

1. **The tests that need a Unix sandbox or a Unix program are compiled only on Unix** (`#[cfg(unix)]`). They are the ten tests named in the context. Their behaviour on Unix is unchanged.
2. **A sandbox answers its platform before it checks the request.** `AppSandbox::start` (macOS only) and `Landlock::start` (Linux only) return `sandbox_unsupported` before `request.validate()`. On the supported platform nothing changes; off it, the refusal names the sandbox and its platform.
3. **A test that runs off Unix checks the refusal.** The `off_unix` module in `crates/ampoule-cli/tests/cli.rs` runs on Windows under Wine: a `vm` command and a `toolchain` command each refuse with `sandbox_unsupported` and say why, and their JSON matches the schema. The `native` test for an unsupported platform (already there, for systems other than macOS and Linux) now passes on Windows.

## Consequences

- **Windows behaviour of the sandboxes is not verified.** Under Wine, only the refusals run. The VM sandbox, the App Sandbox and Landlock are not run on Windows, and nothing in this ADR claims they work there.
- **A Unix-only test set can hide a Unix-only regression on Windows.** The Unix tests still run on macOS and Linux, which are the platforms the sandboxes support, so the set is complete for them.
- **The order change is visible in the error.** A Windows user who runs a native command sees the platform reason first. The CLI's messages and codes do not change.

## Alternatives considered

- **Run the Unix tests under Wine with a Windows shell program.** Rejected: that tests a different program and a different sandbox, and proves nothing about ampoule.
- **Skip the failing tests with a runtime check.** Rejected: a skip that is not a `cfg` hides the decision and reads as a pass.
- **Keep the request check first.** Rejected: it reports a program problem for a platform problem, which the principles forbid (a platform-specific path says so, as the compatibility principles of the project say).

## Open questions

None.

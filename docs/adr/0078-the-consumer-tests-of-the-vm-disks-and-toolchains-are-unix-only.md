---
number: 0078
title: "The consumer's tests of VM runs, disk grants and toolchains are Unix only, as the sandboxes they run are"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0003, 0076]
---
# ADR 0078: The consumer's tests of VM runs, disk grants and toolchains are Unix only, as the sandboxes they run are
Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options, after it was built and verified.

## Context

`ampoule-consumer`'s test file has three modules that run a fake VM, `sh` programs, and a disk writer (`vm_run`, `grant_disks`, `toolchains`). Under Wine, 23 `vm_run` and 5 `grant_disks` tests fail, and `toolchains` has 6 failures, most of them symlinks in packs (see the Windows run, 2026-12-10, `--no-fail-fast`, 56 failures in all before this change). The VM sandbox is Unix only ([ADR 0003](0003-the-command-sandbox.md)). The modules run programs through `sh`, so they test the Unix sandbox, not the product's Windows behaviour. [ADR 0076](0076-unix-only-tests-and-the-sandbox-refusal-first.md) gates the same kind of test in `ampoule-cli`.

## Decision

1. The three modules are compiled only on Unix (`#[cfg(unix)]`). Their Unix behaviour is unchanged, and they still run on macOS and Linux.
2. The consumer's refusal of a VM run on other systems is already tested in `ampoule-cli` ([ADR 0076](0076-unix-only-tests-and-the-sandbox-refusal-first.md)). This ADR adds nothing to that.
3. Symlinks in packs are not gated here. The Windows symlink gap (cause group 3 of the diagnosis) is still open and is fixed in the product, not hidden by this gate.

## Consequences

- A Windows regression in these modules can pass unnoticed. The product code they call is shared with the CLI tests, which do run on Windows for the refusals only. Windows behaviour of these paths is **not verified**.
- Windows test totals drop by the gated tests, not by fixes. Those totals must not be read as Windows passing.

### Criteria and what is verified

- macOS: the three modules still pass (run on 2026-12-10).
- Windows (Wine): the modules are not compiled, so they neither pass nor fail there. Checked by the crosscheck run, which compiles the consumer tests.

## Alternatives considered

- **Port the fake VM to Windows.** Rejected for now: the VM sandbox does not exist on Windows (ADR 0003), so a fake would test only the fake.
- **Keep the tests and mark them ignored on Windows at runtime.** Rejected: a runtime skip reads as a pass.

## Open questions

None.

### Amendment, 2026-12-10: the kept-session files

Three more consumer test files need a VM fixture (`tree_digest` of a fixture image with links, which Wine cannot create, see ADR 0080): `tests/kept_sessions.rs` is Unix only by this ADR, and the `cfg(unix)` file attribute is set on it. Its agent-loop, kept-copy and host-socket checks are not verified on Windows.

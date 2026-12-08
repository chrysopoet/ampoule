---
number: 0006
title: "The sandbox run and its receipt: one call that clones, boots, checks, runs and records"
type: piece
status: Approved
date: 2026-12-05
amends: [0003]
needs: [0003, 0004, 0005]
---
# ADR 0006: The sandbox run and its receipt: one call that clones, boots, checks, runs and records

## Context

[ADR 0003](0003-the-command-sandbox.md) says a run clones the workspace, opens a relay, boots a guest, runs the command, and returns the changeset, a receipt, and the workspace to apply or discard. It lists the receipt's contents as: the digests of the policy and of the base image, the grants, every network decision, the changeset, and the results of the start checks ([ADR 0002](0002-the-sandbox-mechanism.md)). Building it leaves three choices that the approved ADRs do not settle.

- **Where the image digest comes from.** The receipt needs it, but `World` names the image only by its folder. The folder name is the digest by the build's convention ([ADR 0004](0004-the-guest-image-is-reproducible.md)), which is a convention, not a fact the code can check.
- **How the receipt records the policy.** ADR 0003 says "a digest of the policy". A digest needs a hash function, and `ampoule-sandbox` depends on nothing but `ampoule` today.
- **Whether the start-check results reach the caller.** `boot_checked` runs the checks and returns only the guest, so the results are lost before a receipt could hold them.

## Decision

- **`World` names its image's digest.** `World` gains `image_digest`, a lowercase SHA-256 in hex (64 digits). `World::validate` refuses any other value (`policy_invalid`, with a new problem `BadImageDigest`). The caller states the digest; ampoule does not compute it from the folder, and does not check it at run time (ADR 0004 leaves that check open).
- **The receipt records the policy, not a digest of it.** The receipt holds the grants (host folder, guest path and access), the allowed hosts, and each secret binding's name and hosts. It holds no secret value. A digest of the policy can be added once a hash function is a dependency the project chose; no receipt field is a digest of the policy until then.
- **`boot_checked` returns the start checks.** It returns `(Box<dyn Guest>, GuestReport)`. The report is the one the checks passed, so a receipt records what was checked, not what was assumed.
- **`Sandbox::run` is the one call.** A `Sandbox` holds the `Cloner`, the `Machine`, the `Egress` and the expected agent build, each as a reference to its port. `Sandbox::run(&self, request: Request) -> Result<Run, Error>` does, in order:
  1. clones the request's source folder into a workspace;
  2. opens a relay for the request's rules;
  3. builds the world: the workspace at `/work`, read-write, and the request's extra grants, with the image, its digest, the memory, the processors and the relay;
  4. boots it with `boot_checked`, and runs the command in `/work` (unless the command names another folder);
  5. stops the guest and closes the relay;
  6. reads the changeset, and builds the receipt.

  It returns a `Run` with the command's outcome, the receipt, and the workspace. The caller applies or discards the workspace; dropping the `Run` discards it.
- **Every failure after the clone discards the workspace and closes the relay,** and returns the error of the step that failed. Nothing is left behind, and no guest runs after its checks fail.
- **The receipt has no serialised form in the core.** The command renders it as JSON, with its schema ([ADR 0003](0003-the-command-sandbox.md)), in the next piece.
- **Receipt signing is not in this piece** (ADR 0002 leaves it open).
- **The command's time limit is not in this piece.** `GuestCommand` has no limit, and ADR 0003's `--timeout` needs `Guest::exec` to take one, which is a change to a port. It is decided in the piece that adds the command.

### Interface

| Item | Is |
|---|---|
| `Sandbox::new(cloner, machine, egress, expected_build)` | The ports, as references |
| `Request` | `source` (the folder to copy), `image`, `image_digest`, `grants` (extra, never `/work`), `rules` (`EgressRules`), `memory_mib`, `cpus`, `command` |
| `Run` | `outcome` (`GuestOutcome`), `receipt`, `workspace` (`Box<dyn Workspace>`) |
| `Receipt` | `image_digest`, `grants`, `hosts`, `bindings`, `decisions` (the relay's), `changeset`, `checks` (`build`, `interfaces`, `mounts`), `exit` (`GuestExit`) |

### Criteria

- **Contract:** a run with the fakes of `ampoule-testkit` and the real `ampoule-clone` and `ampoule-relay` in a consumer test: the changeset is what the command wrote; the receipt holds the grant, the decision and the checks; applying the workspace changes the source, and discarding leaves it unchanged.
- **Failure:** a clone failure, a relay that cannot listen, a boot that fails, a start check that fails, and a guest lost under the command each return their code, and leave the source folder, the copy folder and the relay socket as they were.
- **No secret in a receipt:** a test runs with a secret bound to a host and checks that neither the receipt's debug output nor any field holds the value.
- **Real machine (opt-in, Mac with libkrun):** an end-to-end run with the real adapters, a request through the relay to a stand-in, and a receipt that records the allowed and the refused host.

## Consequences

**Positive**
- A caller gets one call, and cannot forget a cleanup step.
- The receipt records what was checked and what was allowed, from the same values the run used.
- The core stays free of a hash dependency.

**Negative**
- `World` and `boot_checked` change shape, and every caller of them changes too (the fakes, the contract, the adapter's tests).
- The receipt is not a digest of the policy, so two runs with the same policy are compared by their contents, not by one hash.
- No time limit yet: a command that never ends holds the run until the guest is stopped by its caller.

## Alternatives considered

- **Derive the image digest from the folder name.** Rejected: the name is a convention the code cannot check.
- **Add a hash crate to `ampoule-sandbox` for the policy digest.** Rejected for now: it is a new dependency of the core, which needs its own decision, and the contents of the policy are as useful in a receipt.
- **Keep `boot_checked` as it is, and run the checks again for the receipt.** Rejected: a second check can see a different guest, and it doubles the cost.
- **Put the whole run in the command.** Rejected: the run is the product's call, and the command is an adapter that prints its result ([ADR 0003](0003-the-command-sandbox.md)).

## Open questions

- **The time limit for a command.** Whether `Guest::exec` takes a limit, or the run enforces one by stopping the guest. Decided with the command.
- **A digest of the policy** in the receipt, once a hash function is chosen as a dependency. Its own decision.
- **Receipt signing and its key**, as ADR 0002 leaves open.

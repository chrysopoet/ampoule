---
number: 0029
title: "The default policy: the base image, the workspace, and nothing else"
type: piece
status: Approved
date: 2026-12-05
amends: [0009, 0027]
needs: [0005, 0009, 0027]
---
# ADR 0029: The default policy: the base image, the workspace, and nothing else

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 4 is [ADR 0021](0021-what-ampoule-needs-next.md) B: with no `--policy` and standard input a terminal, `vm run` uses a default policy, so trying the sandbox needs no file. The owner chose its content: the `base` image and no toolchain; a toolchain comes only from a policy the user wrote. [ADR 0005](0005-the-command-sandbox.md) already says what a default grants: the workspace read-write, nothing else, no host.

Today (2026-12-05) `vm run` needs `--policy` or a policy on standard input, and `vm session` needs `--policy` ([ADR 0027](0027-the-sandbox-session.md)). A policy names its image by digest, so the user has to find the digest in `image/lock`.

## Decision

- **The default policy** is the workspace read-write; no other folder, no host, no secret, no `review` pattern; the `base` image whose digest this build's `image/lock` pins for the machine's architecture; 2048 MiB of memory; and half the machine's processors, at least 1 and at most 8. It is made by `ampoule_policy::default_file`, from the lock compiled into the crate, so it is the same in every product that uses the crate.
- **When it is used.** `vm run`: with no `--policy` and standard input a terminal. With standard input not a terminal the policy is read from it, as before, so a command reads its input from standard input when no flag names it (the coding style principles). `vm session`: with no `--policy`, always, since its standard input carries the commands.
- **It is said.** The command writes one line on standard error naming the default and its image, so a user knows what the run was given.
- **An architecture with no pinned base image** (x86-64 today) has no default: the command refuses with `sandbox_unsupported` and asks for a policy.
- **The main README keeps its golden path for now.** The one line (`ampoule vm run --workspace . -- sh -c '...'`) still needs the image built by `image/build` with Docker, until the image is fetched on first use ([ADR 0026](0026-one-list-of-what-comes-next.md) item 9), and a README never promises what is not built. The line is in the root help and the command's README; it moves into the main README's golden path with item 9. This replaces ADR 0021 B's "the main README shows it" until then.

### Criteria

| Criterion | How it is checked |
|---|---|
| The default's digest is the lock's `base` digest for this architecture | A test of `ampoule-policy` |
| `vm run` on a terminal and `vm session` with no `--policy` run with the default | A CLI test with a terminal stood in, and a real-VM test |
| An architecture with no pinned base is refused with `sandbox_unsupported` | A test of `ampoule-policy` |

**Not verified:** Linux and Windows behaviour, as for ADR 0027.

## Consequences

**Positive**
- `ampoule vm run --workspace . -- sh -c 'echo hi > hi.txt'` works with no file, once the image is there.
- The default holds nothing a user did not ask for: no host and no toolchain.

**Negative**
- A user on a terminal who meant to pipe a policy and forgot gets the default, and is told so on standard error.
- A build of ampoule has one default image; a new image needs a new build.

## Alternatives considered

- **`--policy -` for standard input, and the default otherwise, also in scripts.** Rejected: the coding style principles read standard input when no flag names an input, and ADR 0021 B chose the terminal as the test.
- **A default policy file written to the user's folder.** Rejected: a file nobody asked for, and one more place grants are written.
- **Flags for grants** (the plan's old example). Rejected in ADR 0021: a second way to write a policy.
- **A fixed number of processors.** Rejected: the product reads the machine (the simplicity principle, configured automatically).

## Open questions

- None for this piece.

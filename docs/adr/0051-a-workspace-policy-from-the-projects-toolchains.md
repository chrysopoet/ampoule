---
number: 0051
title: "A workspace's first policy names the toolchains its project uses"
type: piece
status: Approved
date: 2026-12-07
amends: [0048]
needs: [0019, 0036, 0048]
---
# ADR 0051: A workspace's first policy names the toolchains its project uses

Approved by the owner on 2026-12-07.

## Context

A VM run reads the workspace's policy, or takes the default one: the base image, with no toolchain pack and no host ([ADR 0048](0048-a-policy-for-each-workspace.md), [ADR 0023](0023-the-default-policy.md)). A pack is added by the person, who edits `toolchains` and locks it. So a Rust project's first run has no `cargo`, a Node project's has no `node`, and nothing says which pack would give it. Another product that runs an agent in ampoule's VM found this at once: its agent fixed a Rust bug, then could not run the tests, because the guest had no `cargo`.

The catalog has packs for `rust`, `node`, `go` and `gcc` ([ADR 0019](0019-toolchain-packs.md)). A pack of the built-in catalog is locked from the catalog's own lines, without the network ([ADR 0036](0036-toolchain-versions-resolved-on-the-users-machine.md)).

### The field

| Who | How it finds a project's toolchain |
|---|---|
| Nixpacks | marker files (`package.json`, `go.mod`, `Cargo.toml`, …); `nixpacks plan` shows the plan before a build |
| mise | `engines.node` in `package.json`, the `go` and `toolchain` lines of `go.mod`, `requires-python`, and its own files |
| Detection libraries (`project-detect`, `projectdetect`, `detect-project`) | marker files in the folder; some read a version from version files, in a set order |
| Dev containers | none: a person names the features |

The common way is marker files, and a version from the project's own pin when it has one. None of them makes a sandbox's policy from it.

## Decision

- **ampoule detects the toolchains a project uses**, from the marker files at the workspace's root: `Cargo.toml` or `rust-toolchain.toml` for `rust`, `package.json` for `node`, `go.mod` for `go`. `gcc` is not detected, because a C project has no file that says so.
- **The version is the project's pin when the catalog has it,** else the catalog's newest: the `channel` of `rust-toolchain.toml`, the `toolchain` line or else the `go` line of `go.mod`, `engines.node` of `package.json` when it names one version. A pin the catalog does not have is reported, with the version the policy names instead.
- **`ampoule policy init` writes the detected packs** in `toolchains`, each with a comment naming the file that showed it, and locks them beside the policy. The file is still the person's: ampoule writes it only through `policy init`, which refuses when a file is there, as before.
- **The detection is in the library,** `ampoule-policy`, as `detect(folder)`, with the file it read for each pack. Writing the policy and its lock is a function of `ampoule-vm`. The command calls both, and so does another product, so both get the same answer ([ADR 0049](0049-the-vm-sandbox-composed-by-a-library.md)).
- **A run never adds packs on its own.** Without a policy file, a run takes the default policy as before. Detection only fills the policy a person asks for.

## Consequences

- A person's first `policy init` in a Rust, Node or Go project gives a policy whose run has the project's toolchain, with no editing.
- Another product can offer its user the same policy, with the same function, and write it only when the user agrees.
- A pin the catalog lacks gives the catalog's version, with a message that says so; the person can edit the file.

## Alternatives considered

- **Add the detected packs to every run without a policy.** No file and no question, but a run's grants would change with the project's files, and a receipt would show packs nobody chose. Rejected.
- **Detect in the other product.** Every product would keep its own rules for marker files. Rejected: one rule in ampoule, in a library.
- **Read every version file** (`.nvmrc`, `.tool-versions`, `mise.toml`). More sources, more rules to keep; the three marker files and their own pins cover the catalog's packs. Left for when a pack needs it.

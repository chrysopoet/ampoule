---
number: 0074
title: "A project's toolchains are read by potion"
type: piece
status: Approved
date: 2026-12-09
amends: [0051]
needs: [0051, 0052]
---
# ADR 0074: A project's toolchains are read by potion

Approved by the owner's instruction of 2026-12-09 to implement phase 2 of organisation ADR 0003 (the ideal sandbox as products).

## Context

[ADR 0051](0051-a-workspace-policy-from-the-projects-toolchains.md) reads a project's marker files in `ampoule-policy` (`detect`), and picks a version from the catalog. Organisation ADR 0003 moves the reading to potion, a library product of packs, as its step 1 (row 3 of its replacement plan): done when the tests of a workspace's first policy pass unchanged, with potion giving the answer. potion's ADR 0002 built `needs`: for each of rust, node and go, the marker file that showed it and a pin, with the same markers and pin rules as ADR 0051.

## Decision

- **`detect` asks potion.** It calls `potion::needs` on `potion_fs::Folder`, and keeps only ampoule's rules: the pin when the catalog has it, else the catalog's newest and the pin reported; a tool with no pack on the architecture left out; `gcc` with Rust ([ADR 0052](0052-rust-brings-its-linker.md)). The signature of `detect` and `Detected` do not change.
- **ampoule's reader is deleted** in the same change: the marker table and the parsers of `rust-toolchain.toml`, `rust-toolchain`, `package.json` and `go.mod`.
- **A pin potion could not read** (`Unparsed`, `Unread`) counts as no pin, as a broken file did before.
- **`ampoule-policy` depends on `potion` and `potion-fs`** by path, while both are developed side by side.

## Consequences

- One reader of project files, in potion; ampoule keeps the catalog's rules until the catalog goes (potion step 6).
- A marker file larger than 1 MiB now gives no pin; before, it was read whole.
- ampoule builds only beside a checkout of potion, as it does with touchmark and spile.

## Alternatives considered

- **Keep ampoule's reader until the catalog goes.** Two readers of the same files would live on. Rejected.
- **Move the catalog matching into potion.** It is the catalog's rule, and potion keeps no catalog. Rejected.

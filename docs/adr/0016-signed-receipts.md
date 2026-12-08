---
number: 0016
title: "Signed receipts: an ed25519 key for each user, a canonical form of the receipt, and a command that verifies one"
type: piece
status: Approved
date: 2026-12-05
amends: [0006, 0007]
needs: [0002, 0006, 0007]
---
# ADR 0016: Signed receipts: an ed25519 key for each user, a canonical form of the receipt, and a command that verifies one

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0002](0002-the-sandbox-mechanism.md) gives every run a receipt (what it was allowed, what it did on the network, what it changed, what the start checks found) and leaves open how a receipt is signed, with which key, and how it is verified. [ADR 0006](0006-the-sandbox-run-and-its-receipt.md) keeps the receipt without a serialised form in the core, and the command renders it as JSON ([ADR 0007](0007-the-sandbox-command.md)). A receipt that is passed on, to a reviewer or to another product, can be changed on the way, and nothing shows it.

A signature needs bytes that every signer and verifier compute the same way. The command's JSON is built with `serde_json`, whose order of keys depends on a feature that another crate in a build can turn on, so the printed text is not a stable input.

## Decision

### The canonical form, in a library

- **A new library crate, `ampoule-receipt`,** owns the receipt's JSON form (moved from the command, which now calls it), its canonical bytes, the signature and the verification. Any product signs and verifies the same way.
- **The canonical bytes** are the line `ampoule-receipt-1`, then the receipt's JSON written with no spaces, the keys of every object in byte order, and strings escaped as JSON escapes them. The writer is the crate's own, and does not depend on the order of `serde_json`'s maps. The receipt holds strings, integers, booleans, lists and objects only.

### The key

- **Each user has one key:** an ed25519 key in `~/.chrysopoet/ampoule/keys/receipt.key`, readable by its owner only, in a folder readable by its owner only. It is made, from the system's random source, the first time a receipt is signed. A key file that others can read is refused, and never used.
- **The key is not per project.** It says which user's ampoule made a receipt, not which project.

### Signing and verifying

- **`ampoule sandbox run --json`** adds `signature` beside the receipt: `{"algorithm": "ed25519", "public_key": HEX, "value": HEX}`, over the receipt's canonical bytes.
- **`ampoule receipt verify [--file FILE]`** reads a run's JSON document (from the file, or standard input) and checks its signature over its receipt. It prints whether it is valid, the key that signed it, and whether that key is this user's. A receipt that does not verify is an error, `receipt_invalid`, with exit code 3, which this ADR adds to the product's codes. A document that is not a run's is `receipt_malformed` (exit 2).
- **`ampoule receipt key`** prints this user's public key, so another machine can know it.
- **A key that cannot be read, made or kept private** is `receipt_key` (exit 1).

### New dependencies

`ed25519-dalek` 2 (signing and verifying) and `getrandom` (the key's seed), in `ampoule-receipt` only.

### Criteria

- The canonical bytes do not depend on the order in which an object's keys were inserted, and escape strings as JSON does; a test pins the bytes of a small receipt.
- A receipt signed and verified is valid; one changed field, a signature from another key, a changed signature or a missing one is `receipt_invalid`; a document that is not a run's is `receipt_malformed`.
- The key is made once, with mode 0600 in a 0700 folder, reused, and refused when others can read it.
- `sandbox run --json` prints a signature that `receipt verify` accepts, through the command, and each output matches its schema.

## Consequences

**Positive**
- A changed receipt is seen by anyone who verifies it, with the command or the library.
- The receipt's form has one home, which the command and any product share.

**Negative**
- A user's key on disk is as safe as the user's account. A key in the system's keychain is the open question of [ADR 0007](0007-the-sandbox-command.md) for secrets, and is not decided here.
- Two new dependencies.
- Whether a key is trusted is the verifier's to decide: the command says only whether it is this user's.

## Alternatives considered

- **A signature over the printed JSON text.** Its keys' order is not stable. Rejected.
- **A digest of the receipt without a key.** Anyone could make a matching one for a changed receipt. Rejected.
- **A key per project.** A user would have one key for each workspace to share. Rejected.
- **A key in the keychain now.** It ties signing to macOS's keychain before secrets have decided how keychains are used. Rejected for now.

## Open questions

- **A key in the system's keychain,** decided with the secrets' store (ADR 0007's open question).
- **Signing a receipt of an engine run.** An engine run has no receipt yet.

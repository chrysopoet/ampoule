---
number: 0072
title: "Receipts are signed through touchmark: canonical JSON and the hybrid signature leave ampoule-receipt"
type: piece
status: Approved
date: 2026-12-09
amends: [0016, 0044]
needs: [0016, 0044, 0066]
---
# ADR 0072: Receipts are signed through touchmark: canonical JSON and the hybrid signature leave ampoule-receipt

Approved by the owner on 2026-12-09.

## Context

[ADR 0016](0016-signed-receipts.md) gave `ampoule-receipt` a canonical form of the receipt and a signature. [ADR 0044](0044-post-quantum-cryptography.md) made the signature Ed25519 and ML-DSA-65 together, on `aws-lc-rs`. Both live in `ampoule-receipt`, beside the receipt's shape and the key kept in the secret store ([ADR 0066](0066-secrets-and-the-receipt-key-in-the-keychain.md)).

The chrysopoet organisation's ADR 0003 splits the ideal sandbox into products. Signed records are **touchmark**, a library alone. touchmark ADR 0001 makes the move its first step, and touchmark ADR 0002 decides what moves:
- canonical JSON;
- the signed bytes, a caller's domain line then the canonical bytes;
- the hybrid rule, in touchmark's core, behind the ports `Signer` and `Verifier`;
- the `aws-lc-rs` key and verifier, in `touchmark-aws-lc`.

The criterion of that step is this repository's: the receipt tests pass unchanged, with the same pinned bytes. [ADR 0053](0053-the-supervisor-moves-to-sequester.md) is the same kind of move, for the supervisor.

## Decision

- **`ampoule-receipt` signs and checks through touchmark.** Its `canonical.rs` and its signing code are deleted, so two implementations do not live on. It depends on `touchmark` and `touchmark-aws-lc` through path dependencies while both are developed side by side, and a git tag once touchmark is stable. Its own dependency on `aws-lc-rs` goes.
- **What stays in `ampoule-receipt`:**
  - the receipt's shape (`receipt_json`, `changes`, `changeset_json`, `exit_json`);
  - the domain line `ampoule-receipt-16`, which it passes to touchmark;
  - `ReceiptKey`, which keeps the 64 bytes of seeds in the secret store, as ADRs 0044 and 0066 decide, and makes the key with `touchmark-aws-lc`;
  - `verify(&document)`, which reads the document's `receipt` and `signature` and asks touchmark.
- **Its interface does not change.** `canonical`, `signed_bytes`, `ALGORITHM`, `PUBLIC_KEY_BYTES` and `SIGNATURE_BYTES` are touchmark's, given under the same names. `Error` keeps its three codes, `receipt_invalid`, `receipt_malformed` and `receipt_key`, and its messages: touchmark's errors map to them by their identity, in one function. One type changes: `canonical`'s error is touchmark's `Error`, where it was a `String`; no caller reads it.
- **Nothing a user sees changes:** the key in the store, the bytes signed, the signature and the receipt are the same, and no command, output or schema changes.
- **The dependency test** allows `ampoule-receipt` to depend on `touchmark` and `touchmark-aws-lc`, and no other ampoule crate to depend on them.

### How it is checked

- **`tests/receipt.rs` passes unchanged:** the pinned signed bytes, RFC 8032's first seed, the exact lengths, each part alone, and the fake store's cases.
- **The other tests and the consumer** pass unchanged.
- **The dependency test** with the new rows.
- **`crosscheck`** before the push.

## Consequences

**Positive**
- The hybrid signature has one home. A change of algorithm, such as the composite form touchmark's step 3 decides, is made there once.
- `ampoule-receipt` holds only what is the sandbox's: the receipt and where its key is kept.

**Negative**
- ampoule builds with touchmark checked out beside it, as it does with sequester and workroom.
- touchmark is public before ampoule.

## Alternatives considered

- **Keep the signature in ampoule, and let touchmark start without it.** Two hybrids would drift, and touchmark would have no first user. Rejected by organisation ADR 0003.
- **Move `ReceiptKey` to touchmark too.** touchmark keeps nothing, so its caller keeps the seeds (touchmark ADR 0002). Rejected.
- **Give new error codes from touchmark.** A breaking change to the command's output with no gain. Rejected.

## Open questions

None.

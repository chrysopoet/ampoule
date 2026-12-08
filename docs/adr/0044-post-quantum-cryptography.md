---
number: 0044
title: "Post-quantum cryptography: the relay's TLS on aws-lc-rs, and receipts signed with Ed25519 and ML-DSA-65 together"
type: piece
status: Approved
date: 2026-12-06
amends: [0016, 0017]
needs: [0016, 0017, 0027]
---
# ADR 0044: Post-quantum cryptography: the relay's TLS on aws-lc-rs, and receipts signed with Ed25519 and ML-DSA-65 together

Approved by the owner's instruction of 2026-12-06 to implement post-quantum cryptography in every product, as the chrysopoet organisation's ADR 0002 decides.

## Context

The chrysopoet organisation's ADR 0002 decides that every TLS connection a product makes or accepts uses the post-quantum hybrid key exchange X25519MLKEM768, through `rustls` with its `aws-lc-rs` provider, and that signatures use ML-DSA-65 together with Ed25519 during the transition, also from `aws-lc-rs`. A test in each product checks what a connection negotiates. Keys trusted only while a run lasts stay classical.

ampoule has three places with cryptography:

- **The relay's HTTPS inspection** ([ADR 0017](0017-https-inspection.md)) is a TLS server to the guest and a TLS client to the host. It used rustls's `ring` provider, which has no post-quantum key exchange; `rustls` 0.23.48 deprecates it for that reason. In a test, it negotiated secp384r1 after a retry.
- **The download adapter** ([ADR 0027](0027-toolchain-packs-as-built.md)) uses `ureq` 3.6, already on the `aws-lc-rs` provider, so it negotiates X25519MLKEM768. Nothing pins it.
- **Signed receipts** ([ADR 0016](0016-signed-receipts.md)) use Ed25519 (`ed25519-dalek`, with `ring` for the random source). A receipt is passed on to a reviewer or another product and may be kept, so its signature should outlast a quantum computer.

The relay's per-run authority (an ECDSA P-256 key and a certificate valid for a day, in memory only) authenticates for one run. Forging it later gains nothing.

## Decision

### TLS

- **The relay uses rustls's `aws-lc-rs` provider** for both connections of an inspected tunnel and for an `https://` URL it fetches. The key exchange offers X25519MLKEM768 first. `rcgen` uses `aws-lc-rs` as well, so the relay no longer builds `ring`'s provider.
- **The authority stays ECDSA P-256,** as ADR 0017 decides. A guest's TLS client would also have to accept an ML-DSA certificate, which most do not yet.
- **`ampoule-download` requires `ureq` 3.6 or later.**
- **Tests pin the key exchange.** The relay's inspection test checks that the guest's side and the host's side both negotiate X25519MLKEM768 in a full handshake, without a retry. The download test checks the same against a TLS server on the loopback that accepts only X25519MLKEM768.
- **An uninspected tunnel** (ADR 0008) carries the guest's own TLS. Its key exchange is the guest program's.

### Receipts

- **A receipt's signature is one composite signature,** algorithm `ed25519+ml-dsa-65`. It keeps the three fields of ADR 0016. `public_key` is the Ed25519 public key (32 bytes) followed by the ML-DSA-65 public key (1952 bytes), in hex. `value` is the Ed25519 signature (64 bytes) followed by the ML-DSA-65 signature (3309 bytes), in hex. Both parts sign the same signed bytes.
- **A receipt verifies only when both parts verify.** A signature with another algorithm, a part missing, or a length that is not exact is `receipt_invalid`. Stripping one part therefore fails.
- **The signed header becomes `ampoule-receipt-10`,** so a signature is bound to the composite form, and bytes signed by an earlier form do not verify.
- **The key file holds two seeds:** the Ed25519 seed and the ML-DSA-65 seed (FIPS 204 key generation from a seed), 64 bytes in hex, in the same file, mode and folder as ADR 0016 decides. Both seeds come from `aws-lc-rs`'s random source. A file of another length is `receipt_key`; its message says when it is a key of the earlier form. No product is public yet, so the earlier form is not read (the chrysopoet compatibility principles).
- **One library.** Both algorithms come from `aws-lc-rs`. `ed25519-dalek` and `ring` leave `ampoule-receipt`. An Ed25519 signature from the same seed is the same as before: the scheme is deterministic.
- **The schema's patterns** for the public key and the signature value come from the crate's constants, so they cannot drift from the code.

## Consequences

**Positive**
- An inspected tunnel's traffic, on both sides, and every download, are protected against harvest-now, decrypt-later.
- A receipt stays verifiable if either Ed25519 or ML-DSA-65 is broken, but not both.
- Receipts, the relay and downloads use one cryptographic library. `ring` and `ed25519-dalek` leave the shipped build: the command ships 137 crates, against 143 before (`cargo tree -e normal,build`, recorded with ledgerbook as measurement `shipped-dependencies`).

**Negative**
- A signature is 3373 bytes and a public key 1984 bytes, against 64 and 32: 6746 and 3968 hex characters in a receipt. `ampoule receipt key` prints a line of 3968 characters.
- A key file of the earlier form is refused. Its owner removes it, and receipts signed with it no longer verify.
- Signing takes about 60 µs more, and verifying about 19 µs more (organisation ADR 0002's measurements).
- `aws-lc-sys` builds C with `cmake`. ampoule already built it for `ureq`.

## Alternatives considered

- **Two signature objects, one per algorithm.** Each part named. Rejected: a verifier that checks only the parts it knows would accept a receipt with one part stripped. One composite value has one rule.
- **ML-DSA-65 alone.** Smaller, and simpler to verify. Rejected for the transition: organisation ADR 0002 decides hybrid signatures.
- **Read a key file of the earlier form, and add an ML-DSA seed to it.** Rejected: no product keeps an earlier form before it is public, and a migration path is code to keep.
- **Keep `ed25519-dalek` for Ed25519.** Rejected: a second library for one algorithm, when `aws-lc-rs` has both.
- **An ML-DSA certificate for the relay's authority.** Rejected: its key lives for one run, and guests' TLS clients would refuse it.

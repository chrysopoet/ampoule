# ampoule-receipt

The receipt of a run in the VM sandbox as JSON, its canonical bytes, and its signature with Ed25519 and ML-DSA-65 together ([ADR 0016](../../docs/adr/0016-signed-receipts.md), [ADR 0044](../../docs/adr/0044-post-quantum-cryptography.md)). The command and any product render, sign and verify a receipt the same way through it.

Depends on [`sequester`](https://github.com/chrysopoet/sequester)'s core, [`ampoule-sandbox`](../ampoule-sandbox/README.md), `serde_json` and `aws-lc-rs` (Ed25519, ML-DSA-65 and the system's random source).

## Interface

| Item | Is |
|---|---|
| `receipt_json(&Receipt)` | The receipt as JSON, in the shape `ampoule schema` describes under `vm_run`: with each command's `published` and `conflicts`, the session's `applied` and `discarded`, the `sockets` it could reach ([ADR 0047](../../docs/adr/0047-a-host-socket-as-a-grant.md)), and where its `policy` was read from ([ADR 0048](../../docs/adr/0048-a-policy-for-each-workspace.md)) ([ADR 0046](../../docs/adr/0046-a-kept-copy-applied-and-reverted-many-times.md)). No secret value |
| `changes`, `changeset_json` | A list of changes, and a changeset, as JSON: each change `{"path", "kind"}` |
| `canonical(&Json)` | Its canonical bytes: no spaces, every object's keys in byte order, strings escaped as JSON does, integers only |
| `signed_bytes(&Json)` | `ampoule-receipt-16`, a newline, then the canonical bytes: what a signature is over |
| `ReceiptKey::load_or_create(path)` | The user's key: an Ed25519 seed and an ML-DSA-65 seed, 64 bytes in hex, made from the system's random source the first time, in a file of mode 0600 in a folder of mode 0700. A file others can read is refused, and so is a key file of the Ed25519-only form (32 bytes) |
| `ReceiptKey::sign(&receipt)` | `{"algorithm": "ed25519+ml-dsa-65", "public_key": HEX, "value": HEX}`: the key and the value are the Ed25519 part, then the ML-DSA-65 part |
| `verify(&document)` | Checks a document's `signature` over its `receipt` (a run's document, or a sandbox session's `finished` event); returns the signer's public key. Both parts must verify |
| `ALGORITHM`, `PUBLIC_KEY_BYTES`, `SIGNATURE_BYTES` | The algorithm a signature names, and the exact lengths of its key (1984 bytes) and value (3373 bytes) |
| `Error` | `receipt_invalid`, `receipt_malformed`, `receipt_key`, from `Error::code` |

```rust
let key = ampoule_receipt::ReceiptKey::load_or_create(path)?;
let receipt = ampoule_receipt::receipt_json(&run.receipt);
let signature = key.sign(&receipt)?;
```

The command keeps the key in `~/.chrysopoet/ampoule/keys/receipt.key`.

## Tests

`tests/receipt.rs` pins the signed bytes of a small receipt and the Ed25519 key of RFC 8032's first seed. It checks that a signed receipt verifies, with exact lengths, and that a changed field, a changed signature, another key, another algorithm or no signature does not. Each part matters alone: either signature changed or stripped, or either key swapped, does not verify. A key file of the Ed25519-only form is refused and kept.

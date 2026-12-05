# ampoule-receipt

The receipt of a run in the VM sandbox as JSON, its canonical bytes, and its ed25519 signature ([ADR 0019](../../docs/adr/0019-signed-receipts.md)). The command and any product render, sign and verify a receipt the same way through it.

Depends on [`ampoule`](../ampoule/README.md), [`ampoule-sandbox`](../ampoule-sandbox/README.md), `serde_json`, `ed25519-dalek` and `ring` (for the system's random source).

## Interface

| Item | Is |
|---|---|
| `receipt_json(&Receipt)` | The receipt as JSON, in the shape `ampoule schema` describes under `vm_run`. No secret value |
| `canonical(&Json)` | Its canonical bytes: no spaces, every object's keys in byte order, strings escaped as JSON does, integers only |
| `signed_bytes(&Json)` | `ampoule-receipt-5`, a newline, then the canonical bytes: what a signature is over |
| `ReceiptKey::load_or_create(path)` | The user's ed25519 key, made from the system's random source the first time, in a file of mode 0600 in a folder of mode 0700. A file others can read is refused |
| `ReceiptKey::sign(&receipt)` | `{"algorithm": "ed25519", "public_key": HEX, "value": HEX}` |
| `verify(&document)` | Checks a document's `signature` over its `receipt` (a run's document, or a sandbox session's `finished` event); returns the signer's public key |
| `Error` | `receipt_invalid`, `receipt_malformed`, `receipt_key`, from `Error::code` |

```rust
let key = ampoule_receipt::ReceiptKey::load_or_create(path)?;
let receipt = ampoule_receipt::receipt_json(&run.receipt);
let signature = key.sign(&receipt)?;
```

The command keeps the key in `~/.chrysopoet/ampoule/keys/receipt.key`.

## Tests

`tests/receipt.rs` pins the signed bytes of a small receipt, and checks that a signed receipt verifies, and that a changed field, a changed signature, another key, another algorithm or no signature does not.

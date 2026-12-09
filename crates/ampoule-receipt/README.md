# ampoule-receipt

The receipt of a run in the VM sandbox as JSON, its canonical bytes, and its signature with Ed25519 and ML-DSA-65 together ([ADR 0016](../../docs/adr/0016-signed-receipts.md), [ADR 0044](../../docs/adr/0044-post-quantum-cryptography.md)). The command and any product render, sign and verify a receipt the same way through it. The canonical form and the signature are [touchmark](https://github.com/chrysopoet/touchmark)'s; this crate gives them its domain line, keeps the key and maps the errors to its codes ([ADR 0072](../../docs/adr/0072-receipts-signed-through-touchmark.md)).

Depends on [`sequester`](https://github.com/chrysopoet/sequester)'s core, [`ampoule-sandbox`](../ampoule-sandbox/README.md), the secret store's port [`ampoule-secrets`](../ampoule-secrets/README.md), `serde_json`, and touchmark's `touchmark` and `touchmark-aws-lc` (Ed25519, ML-DSA-65 and the system's random source, on `aws-lc-rs`).

## Interface

| Item | Is |
|---|---|
| `receipt_json(&Receipt)` | The receipt as JSON, in the shape `ampoule schema` describes under `vm_run`: with each command's `published` and `conflicts`, the session's `applied` and `discarded`, the `sockets` it could reach ([ADR 0047](../../docs/adr/0047-a-host-socket-as-a-grant.md)), and where its `policy` was read from ([ADR 0048](../../docs/adr/0048-a-policy-for-each-workspace.md)) ([ADR 0046](../../docs/adr/0046-a-kept-copy-applied-and-reverted-many-times.md)). No secret value |
| `changes`, `changeset_json` | A list of changes, and a changeset, as JSON: each change `{"path", "kind"}` |
| `canonical(&Json)` | touchmark's canonical bytes: no spaces, every object's keys in byte order, strings escaped as JSON does, integers only |
| `signed_bytes(&Json)` | `ampoule-receipt-16`, a newline, then the canonical bytes: what a signature is over |
| `ReceiptKey::load_or_create(store, account)` | The user's key: an Ed25519 seed and an ML-DSA-65 seed, 64 bytes in hex, kept in the secret store under `account` ([ADR 0066](../../docs/adr/0066-secrets-and-the-receipt-key-in-the-keychain.md)), made from the system's random source and added the first time. When another process adds one meanwhile, that one is used. A kept key of the Ed25519-only form (32 bytes) is refused and left as it is |
| `ReceiptKey::load(store, account)` | The kept key, or `None`; nothing is made |
| `ReceiptKey::sign(&receipt)` | `{"algorithm": "ed25519+ml-dsa-65", "public_key": HEX, "value": HEX}`: the key and the value are the Ed25519 part, then the ML-DSA-65 part |
| `verify(&document)` | Checks a document's `signature` over its `receipt` (a run's document, or a sandbox session's `finished` event); returns the signer's public key. Both parts must verify |
| `ALGORITHM`, `PUBLIC_KEY_BYTES`, `SIGNATURE_BYTES` | touchmark's: the algorithm a signature names, and the exact lengths of its key (1984 bytes) and value (3373 bytes) |
| `Error` | `receipt_invalid`, `receipt_malformed`, `receipt_key`, from `Error::code`; `Error::Store` carries the store's own code |

```rust
let key = ampoule_receipt::ReceiptKey::load_or_create(&store, &account)?;
let receipt = ampoule_receipt::receipt_json(&run.receipt);
let signature = key.sign(&receipt)?;
```

The command keeps the key in the system's secret store, under the account [`ampoule-data`](../ampoule-data/README.md) gives, through [`ampoule-vm`](../ampoule-vm/README.md)'s `Secrets`.

## Tests

`tests/receipt.rs` pins the signed bytes of a small receipt and the Ed25519 key of RFC 8032's first seed. It checks that a signed receipt verifies, with exact lengths, and that a changed field, a changed signature, another key, another algorithm or no signature does not. Each part matters alone: either signature changed or stripped, or either key swapped, does not verify. With the fake store of [`ampoule-testkit`](../ampoule-testkit/README.md): a key is made once and reused, a key another process added meanwhile is the one used, a kept key of the Ed25519-only form is refused and kept, and a store that refuses or is not there gives its own code.

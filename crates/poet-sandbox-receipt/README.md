# poet-sandbox-receipt

The receipt of a run in the VM sandbox as JSON, its canonical bytes, and its signature with Ed25519 and ML-DSA-65 together ([ADR cz6e](../../docs/adr/sandbox-architecture.md)). The command and any product render, sign and verify a receipt the same way through it. The canonical form, the signature and the chain of the boundary log are [poet-seal](https://github.com/chrysopoet/seal)'s; this crate gives them its domain line, keeps the key and maps the errors to its codes.

Depends on [`poet-proc`](https://github.com/chrysopoet/proc)'s core, [`poet-sandbox`](../poet-sandbox/README.md), the secret store's port [`poet-sandbox-secrets`](../poet-sandbox-secrets/README.md), `serde_json`, and `poet-seal` and `poet-seal-aws-lc` (Ed25519, ML-DSA-65 and the system's random source, on `aws-lc-rs`).

## Interface

| Item | Is |
|---|---|
| `receipt_json(&Receipt, &ReceiptKey)` | The receipt as JSON, in the shape `poet-sandbox schema` describes under `vm_run`: with each command's `published` and `conflicts`, the session's `applied` and `discarded`, the `sockets` it could reach, where its `policy` was read from, for a clone of a swarm the kept state's digest it went on from (`clone_of`, otherwise `null`), each seed the guest saw by its path and digest (`seeds`), and its boundary log. No secret value |
| `boundary_log(&[Decision], &ReceiptKey)` | The receipt's `decisions`: a `poet-seal` chain record (`poet-seal-chain-1`), one event for each network decision in order, each event the decision's fields, sealed with the key under the receipt's domain line |
| `changes`, `changeset_json` | A list of changes, and a changeset, as JSON: each change `{"path", "kind"}` |
| `canonical(&Json)` | `poet-seal`'s canonical bytes: no spaces, every object's keys in byte order, strings escaped as JSON does, integers only |
| `signed_bytes(&Json)` | `poet-sandbox-receipt-1`, a newline, then the canonical bytes: what a signature is over. The log's seal is made under the same line followed by `poet-seal`'s own, so it is never valid as a receipt's signature |
| `ReceiptKey::load_or_create(store, account)` | The user's key: an Ed25519 seed and an ML-DSA-65 seed, 64 bytes in hex, kept in the secret store under `account`, made from the system's random source and added the first time. When another process adds one meanwhile, that one is used. A kept key of the Ed25519-only form (32 bytes) is refused and left as it is |
| `ReceiptKey::load(store, account)` | The kept key, or `None`; nothing is made |
| `ReceiptKey::warm()` | Seals an empty log and drops it, so the one-time set-up of a process's first seal (about 20 ms) is paid off the path of a run. Changes nothing a later seal or signature gives |
| `ReceiptKey::sign(&receipt)` | `{"algorithm": "id-MLDSA65-Ed25519-SHA512", "public_key": HEX, "value": HEX}`: the key and the value are the ML-DSA-65 part, then the Ed25519 part |
| `verify(&document)` | Checks a document's `receipt` (a run's document, or a sandbox session's `finished` event): its boundary log first, so a changed decision is `receipt_log_broken` at its index, then its `signature`, of which both parts must verify, then that the log is sealed with the key that signed it. Returns the signer's public key |
| `ALGORITHM`, `PUBLIC_KEY_BYTES`, `SIGNATURE_BYTES` | `poet-seal`'s: the algorithm a signature names, and the exact lengths of its key (1984 bytes) and value (3373 bytes) |
| `Error` | `receipt_invalid`, `receipt_malformed`, `receipt_key`, and for the boundary log `receipt_log_broken` (with the index), `receipt_log_seal`, `receipt_log_head`, `receipt_log_malformed`, from `Error::code`; `Error::Store` carries the store's own code |

```rust
let key = poet_sandbox_receipt::ReceiptKey::load_or_create(&store, &account)?;
let receipt = poet_sandbox_receipt::receipt_json(&run.receipt, &key)?;
let signature = key.sign(&receipt)?;
```

The command keeps the key in the system's secret store, under the account [`poet-sandbox-data`](../poet-sandbox-data/README.md) gives, through [`poet-sandbox-vm`](../poet-sandbox-vm/README.md)'s `Secrets`.

RFC 10073 uses a separate `receipt-key-rfc10073` account. The first signing run creates a fresh key there and leaves the old account untouched. Record the new public key with `poet-sandbox receipt key` and update trusted pins through an authenticated channel. The new verifier rejects old signatures. Keep the prior verifier and trusted key for archives.

## Tests

`tests/receipt.rs` pins the signed bytes of a small receipt, its log's seal aside, with the log's link made by `shasum -a 512`, and the Ed25519 key of RFC 8032's first seed. It checks that each decision is an event of the log in order, that a changed, removed or added decision fails at the index of the first that differs, also when the receipt is signed again, and that a log sealed with another key, a changed count, and a log that is not a chain each have their own code. It checks that a signed receipt verifies, with exact lengths, and that a changed field, a changed signature, another key, another algorithm or no signature does not. Each part matters alone: either signature changed or stripped, or either key swapped, does not verify. With the fake store of [`poet-sandbox-testkit`](../poet-sandbox-testkit/README.md): a key is made once and reused, a key another process added meanwhile is the one used, a kept key of the Ed25519-only form is refused and kept, and a store that refuses or is not there gives its own code.

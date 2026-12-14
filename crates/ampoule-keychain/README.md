# ampoule-keychain

The secret store's adapter for the macOS Keychain ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)). Each value is a generic password item in the user's default keychain, under the service `ampoule`, with the account [`ampoule-data`](../ampoule-data/README.md) gives. The value goes to the Keychain's API in memory, never on a command line. The crate is empty on other systems.

It depends on the port, [`ampoule-secrets`](../ampoule-secrets/README.md), and on `security-framework` (with its `-sys` crate and `core-foundation`), without its default features.

| Item | Is |
|---|---|
| `KeychainStore::default()` | ampoule's items, under the service `ampoule` |
| `KeychainStore::new(service)` | Items under another service name, such as a test's own |

## What the Keychain decides

- The program that made an item reads it without a question. A program built again is another program to the Keychain, so after a rebuild macOS asks once to allow the access; with no way to ask (no window server, as over SSH) the call fails with `secret_store_failed`, and the Keychain's status is in the error.
- An item is readable only while the keychain is unlocked, which it is while the user is logged in.

## Tests

`tests/keychain.rs` runs the secret store's contract against the real Keychain, under a service name of the test run's own, and removes every item it made. It is in the 1-hour group, which holds the tests that need the Keychain: `cargo test -p ampoule-keychain -- --ignored`.

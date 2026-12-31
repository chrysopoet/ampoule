# poet-sandbox-secrets

The secret store's port ([ADR cz6e](../../docs/adr/sandbox-architecture.md)): where poet-sandbox keeps the values of a workspace's secrets and the user's receipt key. Each system's keychain is an adapter of it. It depends on nothing, and nothing of a store's technology crosses it.

## Interface

| Item | Is |
|---|---|
| `SecretStore` | `read(account)` gives the value or `None`; `add(account, value)` keeps one only where there is none, and says whether it did, so of two at once one wins; `write(account, value)` keeps one in place of the old and says whether one was replaced; `delete(account)` says whether there was one. Values are bytes |
| `SecretError` | `Unsupported { system }` (`secret_store_unsupported`): this system has no store poet-sandbox supports yet. `Failed { detail, status }` (`secret_store_failed`): the store refused, such as a locked keychain or an access the user did not allow. `code()`, `CODES` |
| `UnsupportedStore` | The store of a system with no adapter yet: every call is `Unsupported`, so a caller never falls back to a weaker place |
| `SERVICE` | `poet-sandbox`: the service name of poet-sandbox's items, in a keychain that groups them so |

An account is a string the caller builds; poet-sandbox's are given by [`poet-sandbox-data`](../poet-sandbox-data/README.md). The adapters are [`poet-sandbox-keychain`](../poet-sandbox-keychain/README.md) on macOS; Linux (Secret Service) and Windows (Credential Manager) are adapters still to build on those systems. [`poet-sandbox-vm`](../poet-sandbox-vm/README.md)'s `system_store()` chooses one.

Every adapter passes `secret_store_contract!` of [`poet-sandbox-testkit`](../poet-sandbox-testkit/README.md), which also has the fake store.

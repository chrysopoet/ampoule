# ampoule-secrets

The secret store's port ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): where ampoule keeps the values of a workspace's secrets and the user's receipt key. Each system's keychain is an adapter of it. It depends on nothing, and nothing of a store's technology crosses it.

## Interface

| Item | Is |
|---|---|
| `SecretStore` | `read(account)` gives the value or `None`; `add(account, value)` keeps one only where there is none, and says whether it did, so of two at once one wins; `write(account, value)` keeps one in place of the old and says whether one was replaced; `delete(account)` says whether there was one. Values are bytes |
| `SecretError` | `Unsupported { system }` (`secret_store_unsupported`): this system has no store ampoule supports yet. `Failed { detail, status }` (`secret_store_failed`): the store refused, such as a locked keychain or an access the user did not allow. `code()`, `CODES` |
| `UnsupportedStore` | The store of a system with no adapter yet: every call is `Unsupported`, so a caller never falls back to a weaker place |
| `SERVICE` | `ampoule`: the service name of ampoule's items, in a keychain that groups them so |

An account is a string the caller builds; ampoule's are given by [`ampoule-data`](../ampoule-data/README.md). The adapters are [`ampoule-keychain`](../ampoule-keychain/README.md) on macOS; Linux (Secret Service) and Windows (Credential Manager) are adapters still to build on those systems. [`ampoule-vm`](../ampoule-vm/README.md)'s `system_store()` chooses one.

Every adapter passes `secret_store_contract!` of [`ampoule-testkit`](../ampoule-testkit/README.md), which also has the fake store.

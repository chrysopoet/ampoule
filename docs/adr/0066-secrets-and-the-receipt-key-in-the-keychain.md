---
number: 0066
title: "Secrets and the receipt key in the system's keychain, behind one port"
type: piece
status: Approved
date: 2026-12-09
amends: [0007, 0016]
needs: [0007, 0016, 0044, 0049]
---
# ADR 0066: Secrets and the receipt key in the system's keychain, behind one port

Approved by the owner's standing instruction of 2026-12-09 to approve ampoule's ADRs with the recommended options.

## Context

A workspace's secret is a file, `~/.chrysopoet/workspaces/<name>/ampoule/secrets/<NAME>`, readable by its owner only ([ADR 0007](0007-the-sandbox-command.md), option A), and the user's receipt key is a file, `~/.chrysopoet/ampoule/keys/receipt.key` ([ADR 0016](0016-signed-receipts.md), [ADR 0044](0044-post-quantum-cryptography.md)). Both ADRs left the system's keychain open, to be decided together with how keychains are used. A file is as safe as the user's account: any program the user runs reads it, a backup copies it in the clear, and it is there while the screen is locked. The secrets are written by hand into the file; ampoule has no command for them.

The owner decided the store (plan decision 3.1.14): the system's keychain behind one port, Keychain on macOS, Secret Service on Linux, Credential Manager on Windows, the last two built on their machines.

Checked on 2026-12-09:

- **No other chrysopoet product keeps a secret in a keychain yet.** `security-framework` is the crate Rust programs use for the macOS Keychain's API.
- **`security-framework` 3.7.0 is already in ampoule's lock,** through the test dependency `jsonschema` (`reqwest`, `rustls-platform-verifier`), so it adds no version.
- **The Keychain follows `HOME`.** A program run with another `HOME` (as the command's tests run, and as a tool that keeps its data apart does) does not reach the user's default keychain: an item added through the default keychain failed with status `-60008` from the command, and did not return within 15 s from a throwaway program, while the same item added to the login keychain opened by its path succeeded. Tried under a service of its own, removed after.
- **An item made by one program is read by another only after the user allows it:** a read from another program blocks on the system's question. Removing such an item by its names (`SecItemDelete`) is refused from a program without the right (`-25244`), and allowed to the `security` tool without a question.
- **What a run pays:** measurement `keychain-read` (batch `20261209T002531-fa77`, 30 runs on an Apple M5 Pro, macOS 27.2.1): the first read of a 128-byte item in a fresh process is 1.18 ms at the median (0.79 to 1.46 ms); the same bytes from a private file 31 µs (27 to 57 µs). A run reads the key once and each secret its policy names once; a world's boot is about 150 ms ([ADR 0011](0011-the-command-sandbox-against-its-criteria.md)).

## Decision

### One port, an adapter for each system

- **A new crate, `ampoule-secrets`, is the port:** `SecretStore` with `read(account)`, `add(account, value)` (keeps a value only where there is none, so of two at once one wins), `write(account, value)` (in place of the old) and `delete(account)`. Values are bytes. It depends on nothing.
- **Its errors say what a caller can do:** `secret_store_unsupported` (this system has no adapter yet; exit 2) and `secret_store_failed` (the store refused: locked, the user did not allow the access, or no way to ask; exit 1), with the store's status as data.
- **A new crate, `ampoule-keychain`, is the macOS adapter:** each value a generic password item under the service `ampoule`, in the user's **login keychain, found from the system's record of the user, not from `HOME`**. The value goes to the Keychain's API in memory, never on a command line. The crate is empty on other systems.
- **Linux and Windows get `UnsupportedStore`:** every call is `secret_store_unsupported`. Nothing falls back to a file. Their adapters (Secret Service, Credential Manager) are one crate each, built on those systems (plan steps 38 and 39).
- **`ampoule-vm` chooses the store** (`system_store()`), and `Secrets` gives a caller a workspace's secrets and the receipt key over any store; another product passes its own. `Vm::new` takes a `Secrets`.

### What is kept, under which account

- **An account is `<id>/secret/<NAME>` or `<id>/receipt-key`.** The id is 128 random bits in a file `store-id`, in ampoule's folder of the workspace for a secret, and in `~/.chrysopoet/ampoule/` for the key; `ampoule-data` makes and reads it. The id moves with the workspace's folder, so a renamed workspace keeps its secrets, and a new workspace of an old name gets none of the old one's. A home of a test's own has ids of its own, so a test never meets the user's items.
- **The receipt key is the same two seeds as before,** in hex, added once; when another process adds one meanwhile, that one is used. The key is read once per `Secrets` and kept in memory.
- **The old files are not read.** Backwards compatibility is not required while ampoule is incubating: a secret file is ignored, and the key file is not imported, so a user's next run makes a new key. This is a breaking change.

### Commands

- **`ampoule secret set NAME [--workspace DIR]`** keeps the value read from standard input, never from an argument: on a terminal, one line typed without echo; otherwise all of standard input, newlines at its end removed. The name and the value are checked by the sandbox's rule first. Its answer is `secret_set`.
- **`ampoule secret delete NAME [--workspace DIR] [--yes]`** removes it after the user types its name, or with `--yes`. Its answer is `secret_delete`.
- **`receipt verify` never makes a key:** `this_users_key` is `null` on a system with no store.
- **A store that refuses while a policy's secret is read** is reported as itself, not as a policy that is not valid.

### New dependencies

In `ampoule-keychain`, on macOS only: `security-framework` 3 without its default features, `security-framework-sys` and `libc` (the last two come with it already). Counted with `cargo tree -e normal` on `ampoule-cli`: on macOS 127 crates before, 133 after (the two new ampoule crates, and `security-framework`, `security-framework-sys`, `core-foundation`, `core-foundation-sys`); on Linux and Windows one more, `ampoule-secrets`, and no external one.

### Criteria

- Every adapter passes the same contract: nothing for a new account; any bytes back as written; a write replaces and says so; an add never replaces; of two adds at once one wins; a delete says whether there was a value; accounts are apart. The fake passes it in every test run, and the Keychain adapter on this Mac, in the 1-hour group, with a `HOME` of its own too.
- A secret's value and the key are in no file of the home.
- A run through the command on a real VM signs its receipt with the kept key, and the receipt verifies as this user's.

## Consequences

**Positive**
- A secret and the key are encrypted at rest, unreadable while the keychain is locked, and readable without a question only by the program that made them.
- Secrets have a command, so a user no longer writes a file by hand and sets its mode.
- Adding Linux or Windows is one adapter that passes the contract.

**Negative**
- On Linux and Windows the VM sandbox cannot sign a receipt or read a secret until their adapters are built: `secret_store_unsupported`. Those systems were not verified in behaviour before either.
- A rebuilt `ampoule` is another program to the Keychain, so macOS asks once to allow it; with no window server (over SSH) the call is `secret_store_failed`. A product that reads ampoule's items through its own binary is asked too.
- A deleted workspace's secrets stay in the keychain, under an id nothing points to.
- The login keychain is used, not another default keychain a user may have chosen.
- About 1.2 ms per process for the key, against 31 µs for the file.

## Alternatives considered

- **Keep the files.** The owner's decision 3.1.14 is a keychain. Rejected.
- **Files on Linux and Windows until their adapters.** Two places for one secret, and a weaker one on two systems without the user's choice. Rejected: the store says it is not there.
- **The default keychain through `HOME`.** A program run with another `HOME` cannot reach it, and a test home would hang on the system's question. Rejected.
- **The data protection keychain.** Needs a signing identity with keychain entitlements; ampoule has none ([ADR 0002](0002-the-sandbox-mechanism.md)). Rejected for now.
- **Accounts named by the workspace's name.** A rename would lose the secrets, and a new workspace of the same name would get the old one's. Rejected.
- **The `keyring` crate.** One crate for all three systems, but it hides each store's errors behind its own and brings a D-Bus stack on Linux before that adapter is built and tested there. Rejected.
- **An environment variable to choose a test store.** A location from the environment, which the product's rules forbid. Rejected.

## Open questions

- **Listing a workspace's secrets** (`secret list`), and removing a workspace's secrets when the workspace is deleted.
- **The Linux and Windows adapters,** with plan steps 38 and 39.

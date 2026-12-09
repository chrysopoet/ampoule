//! The Keychain adapter against the secret store's contract (ADR 0066). It uses the user's real
//! default keychain, under a service name of this test run's own, and removes every item it made,
//! so it is in the 1-hour group, which holds the tests that need the Keychain:
//!
//! cargo test -p ampoule-keychain -- --ignored

#![cfg(target_os = "macos")]

use std::sync::Arc;

use ampoule_keychain::KeychainStore;
use ampoule_secrets::SecretStore;
use ampoule_testkit::secret_store_contract::Subject;

/// The Keychain under a service name of this run's own, never the user's `ampoule` items.
struct Keychain;

impl Subject for Keychain {
    fn store(&self) -> Arc<dyn SecretStore> {
        Arc::new(KeychainStore::new(&format!(
            "ampoule-test-{}",
            std::process::id()
        )))
    }
}

ampoule_testkit::secret_store_contract!(Keychain; #[ignore = "uses the user's Keychain"]);

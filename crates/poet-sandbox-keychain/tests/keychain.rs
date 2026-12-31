//! The Keychain adapter against the secret store's contract. It uses the user's real
//! default keychain, under a service name of this test run's own, and removes every item it made,
//! so it is in the 1-hour group, which holds the tests that need the Keychain:
//!
//! cargo test -p poet-sandbox-keychain -- --ignored

#![cfg(target_os = "macos")]

use std::sync::Arc;

use poet_sandbox_keychain::KeychainStore;
use poet_sandbox_secrets::SecretStore;
use poet_sandbox_testkit::secret_store_contract::Subject;

/// The Keychain under a service name of this run's own, never the user's `poet-sandbox` items.
struct Keychain;

impl Subject for Keychain {
    fn store(&self) -> Arc<dyn SecretStore> {
        Arc::new(KeychainStore::new(&format!(
            "poet-sandbox-test-{}",
            std::process::id()
        )))
    }
}

poet_sandbox_testkit::secret_store_contract!(Keychain; #[ignore = "uses the user's Keychain"]);

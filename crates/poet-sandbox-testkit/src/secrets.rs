//! A fake secret store, in memory, that fails on demand.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use poet_sandbox_secrets::{SecretError, SecretStore};

/// A [`SecretStore`] in memory, shared between its clones, that fails on demand as a locked
/// keychain would.
#[derive(Debug, Default, Clone)]
pub struct FakeSecretStore {
    values: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    /// Every call fails with [`SecretError::Failed`], as a locked store or a refused access would.
    pub refusing: bool,
}

impl FakeSecretStore {
    /// A store that refuses every call.
    pub fn refusing() -> FakeSecretStore {
        FakeSecretStore {
            refusing: true,
            ..FakeSecretStore::default()
        }
    }

    /// The accounts it holds a value for, sorted, so a test sees what was kept.
    pub fn accounts(&self) -> Vec<String> {
        let mut accounts: Vec<String> = self.values().keys().cloned().collect();
        accounts.sort();
        accounts
    }

    fn values(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<u8>>> {
        self.values.lock().expect("the fake store's values")
    }

    fn check(&self) -> Result<(), SecretError> {
        if self.refusing {
            return Err(SecretError::Failed {
                detail: "the fake store refuses".to_string(),
                status: None,
            });
        }
        Ok(())
    }
}

impl SecretStore for FakeSecretStore {
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
        self.check()?;
        Ok(self.values().get(account).cloned())
    }

    fn add(&self, account: &str, value: &[u8]) -> Result<bool, SecretError> {
        self.check()?;
        let mut values = self.values();
        if values.contains_key(account) {
            return Ok(false);
        }
        values.insert(account.to_string(), value.to_vec());
        Ok(true)
    }

    fn write(&self, account: &str, value: &[u8]) -> Result<bool, SecretError> {
        self.check()?;
        Ok(self
            .values()
            .insert(account.to_string(), value.to_vec())
            .is_some())
    }

    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        self.check()?;
        Ok(self.values().remove(account).is_some())
    }
}

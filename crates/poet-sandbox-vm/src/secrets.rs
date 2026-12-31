//! A workspace's secrets and the user's receipt key, in the system's secret store. The
//! store is chosen here, for every caller: the Keychain on macOS; a system with no adapter yet gets
//! a store that refuses, so nothing is kept in a weaker place.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use poet_sandbox_data::{Locations, Workspace};
use poet_sandbox_receipt::ReceiptKey;
use poet_sandbox_secrets::SecretStore;

use crate::VmError;

/// The secret store of this system: the Keychain on macOS, under the service `poet-sandbox`. On a system
/// whose adapter is not built yet (Linux, Windows), every call is `secret_store_unsupported`.
pub fn system_store() -> Arc<dyn SecretStore> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(poet_sandbox_keychain::KeychainStore::default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(poet_sandbox_secrets::UnsupportedStore)
    }
}

/// Where poet-sandbox keeps its data, with the secret store that holds its secrets and its receipt key.
pub struct Secrets {
    locations: Locations,
    store: Arc<dyn SecretStore>,
    key: OnceLock<Arc<ReceiptKey>>,
}

impl Secrets {
    /// The secrets of `locations`, kept in `store`. Another product gives its own store, such as a
    /// fake in its tests.
    pub fn new(locations: Locations, store: Arc<dyn SecretStore>) -> Secrets {
        Secrets {
            locations,
            store,
            key: OnceLock::new(),
        }
    }

    /// This user's locations, with this system's store ([`system_store`]).
    pub fn here() -> Result<Secrets, VmError> {
        Ok(Secrets::new(Locations::here()?, system_store()))
    }

    /// Where poet-sandbox keeps its data.
    pub fn locations(&self) -> &Locations {
        &self.locations
    }

    /// Keeps `value` as the secret `name` of the workspace of `project`, in place of the value it
    /// had. Returns whether one was replaced. The name is checked by the sandbox's rule (letters,
    /// digits and `_`) and the value must not be empty, so a value kept here is one a policy can use.
    pub fn write(&self, project: &Path, name: &str, value: &[u8]) -> Result<bool, VmError> {
        poet_sandbox::Secret::new(name, value.to_vec()).map_err(poet_sandbox::Error::from)?;
        let account = self.account(project, name)?;
        Ok(self.store.write(&account, value)?)
    }

    /// Removes the secret `name` of the workspace of `project`. Returns whether it had a value.
    pub fn delete(&self, project: &Path, name: &str) -> Result<bool, VmError> {
        poet_sandbox::Secret::new(name, b"-".to_vec()).map_err(poet_sandbox::Error::from)?;
        let account = self.account(project, name)?;
        Ok(self.store.delete(&account)?)
    }

    /// The value of the secret `name` of `workspace`, or `None` when it has none.
    pub fn read(&self, workspace: &Workspace, name: &str) -> Result<Option<Vec<u8>>, VmError> {
        let account = self.locations.secret_account(workspace, name)?;
        Ok(self.store.read(&account)?)
    }

    /// This user's receipt key, made and kept the first time. It is read once, then
    /// kept in memory for this value's life.
    pub fn receipt_key(&self) -> Result<Arc<ReceiptKey>, VmError> {
        if let Some(key) = self.key.get() {
            return Ok(key.clone());
        }
        let account = self.locations.receipt_key_account()?;
        let key = Arc::new(ReceiptKey::load_or_create(&*self.store, &account)?);
        Ok(self.key.get_or_init(|| key).clone())
    }

    /// This user's receipt key when one is kept, or `None`. Nothing is made.
    pub fn find_receipt_key(&self) -> Result<Option<Arc<ReceiptKey>>, VmError> {
        if let Some(key) = self.key.get() {
            return Ok(Some(key.clone()));
        }
        let account = self.locations.receipt_key_account()?;
        Ok(ReceiptKey::load(&*self.store, &account)?.map(Arc::new))
    }

    fn account(&self, project: &Path, name: &str) -> Result<String, VmError> {
        let project = std::fs::canonicalize(project).map_err(poet_sandbox_data::DataError::Io)?;
        let workspace = self.locations.workspace_of(&project)?;
        Ok(self.locations.secret_account(&workspace, name)?)
    }
}

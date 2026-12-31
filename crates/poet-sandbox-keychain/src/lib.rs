//! The secret store adapter for the macOS Keychain. Each value is a generic password
//! item in the user's login keychain, under one service name, with the account as the item's
//! account. The value is given to the Keychain's API in memory, never on a command line.
//!
//! The login keychain is found from the system's record of the user, not from `HOME`: a program
//! run with another `HOME`, as a test or a tool that keeps its data apart does, still reaches the
//! user's keychain, where the default keychain would be looked for under that `HOME` and not found.
//!
//! The Keychain lets the program that made an item read it without asking. A program built again
//! is another program to it, so after a rebuild macOS may ask the user to allow the access once; with
//! no way to ask (no window server, as over SSH), the call fails with `secret_store_failed`.
//!
//! The crate is empty on other systems.
#![cfg(target_os = "macos")]
// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

use std::ffi::CStr;
use std::path::PathBuf;

use poet_sandbox_secrets::{SecretError, SecretStore};
use security_framework::base::Error;
use security_framework::item::{ItemClass, ItemSearchOptions};
use security_framework::os::macos::keychain::SecKeychain;
use security_framework_sys::base::{errSecDuplicateItem, errSecItemNotFound};

/// The login keychain's file, in the user's home folder.
const LOGIN_KEYCHAIN: &str = "Library/Keychains/login.keychain-db";

/// The user's login keychain, under one service name.
#[derive(Debug, Clone)]
pub struct KeychainStore {
    service: String,
}

impl Default for KeychainStore {
    /// poet-sandbox's items, under [`poet_sandbox_secrets::SERVICE`].
    fn default() -> Self {
        Self::new(poet_sandbox_secrets::SERVICE)
    }
}

impl KeychainStore {
    /// Items under another service name, such as one for each test, so a test never touches the
    /// user's own items.
    pub fn new(service: &str) -> Self {
        Self {
            service: service.to_string(),
        }
    }

    /// The user's login keychain, opened. A user with none is `secret_store_failed`.
    fn keychain(&self) -> Result<SecKeychain, SecretError> {
        let path = user_home()?.join(LOGIN_KEYCHAIN);
        if !path.is_file() {
            return Err(SecretError::Failed {
                detail: format!("the user has no login keychain at {}", path.display()),
                status: None,
            });
        }
        SecKeychain::open(&path).map_err(failed)
    }
}

/// The home folder of the user running the program, from the system's record of users.
fn user_home() -> Result<PathBuf, SecretError> {
    let unknown = |detail: String| SecretError::Failed {
        detail,
        status: None,
    };
    let mut record: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is to memory this function owns and outlives the call; the buffer's
    // length is the one given.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut record,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() || record.pw_dir.is_null() {
        return Err(unknown(format!(
            "the user's record cannot be read (status {status})"
        )));
    }
    // SAFETY: `pw_dir` points into `buffer`, as a C string the call wrote.
    let home = unsafe { CStr::from_ptr(record.pw_dir) };
    Ok(PathBuf::from(home.to_string_lossy().into_owned()))
}

/// The store's refusal, with its status: the detail is the Keychain's own message.
fn failed(error: Error) -> SecretError {
    SecretError::Failed {
        detail: error.message().unwrap_or_else(|| error.to_string()),
        status: Some(error.code()),
    }
}

impl SecretStore for KeychainStore {
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
        match self
            .keychain()?
            .find_generic_password(&self.service, account)
        {
            Ok((value, _)) => Ok(Some(value.to_owned())),
            Err(error) if error.code() == errSecItemNotFound => Ok(None),
            Err(error) => Err(failed(error)),
        }
    }

    fn add(&self, account: &str, value: &[u8]) -> Result<bool, SecretError> {
        match self
            .keychain()?
            .add_generic_password(&self.service, account, value)
        {
            Ok(()) => Ok(true),
            Err(error) if error.code() == errSecDuplicateItem => Ok(false),
            Err(error) => Err(failed(error)),
        }
    }

    fn write(&self, account: &str, value: &[u8]) -> Result<bool, SecretError> {
        let keychain = self.keychain()?;
        match keychain.find_generic_password(&self.service, account) {
            Ok((_, mut item)) => item.set_password(value).map(|()| true).map_err(failed),
            Err(error) if error.code() == errSecItemNotFound => keychain
                .add_generic_password(&self.service, account, value)
                .map(|()| false)
                .map_err(failed),
            Err(error) => Err(failed(error)),
        }
    }

    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        // Found by its names only, never its value, so removing an item asks nothing.
        let result = ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .keychains(&[self.keychain()?])
            .service(&self.service)
            .account(account)
            .delete();
        match result {
            Ok(()) => Ok(true),
            Err(error) if error.code() == errSecItemNotFound => Ok(false),
            Err(error) => Err(failed(error)),
        }
    }
}

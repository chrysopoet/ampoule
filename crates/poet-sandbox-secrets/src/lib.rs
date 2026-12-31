//! The secret store: the port through which poet-sandbox keeps the values of a workspace's
//! secrets and the user's receipt key, in the system's keychain. Each system's keychain is one
//! adapter; a system that has none yet answers [`SecretError::Unsupported`] through
//! [`UnsupportedStore`], so nothing falls back to a file.
//!
//! An item is named by its account, a string the caller builds (poet-sandbox's locations give it). Values
//! are bytes, and never shown by this crate.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

use std::fmt;

/// The service name every item of poet-sandbox is kept under, in a keychain that groups items so.
pub const SERVICE: &str = "poet-sandbox";

/// A store of secret values, by account. Every adapter passes the same contract
/// (`poet-sandbox-testkit`'s `secret_store_contract`).
pub trait SecretStore: Send + Sync {
    /// The value kept for `account`, or `None` when there is none.
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, SecretError>;

    /// Keeps `value` for `account`, unless a value is kept for it already: `Ok(false)` then, and the
    /// value kept is not changed. Two callers that add at once never both win.
    fn add(&self, account: &str, value: &[u8]) -> Result<bool, SecretError>;

    /// Keeps `value` for `account`, in place of a value kept for it before. Returns whether one was
    /// replaced.
    fn write(&self, account: &str, value: &[u8]) -> Result<bool, SecretError>;

    /// Removes the value kept for `account`. Returns whether there was one.
    fn delete(&self, account: &str) -> Result<bool, SecretError>;
}

/// What went wrong in a secret store. Each case says what a caller can do.
#[derive(Debug)]
pub enum SecretError {
    /// This system has no store poet-sandbox supports yet: `secret_store_unsupported`. Nothing else can
    /// be done on this system.
    Unsupported {
        /// The system, as Rust names it (`linux`, `windows`).
        system: &'static str,
    },
    /// The store is there, but refused or failed: locked, access not allowed, or no way to ask the
    /// user: `secret_store_failed`. The user may unlock it or allow the access, and try again.
    Failed {
        /// What the store said, for people.
        detail: String,
        /// The store's own status code, when it gives one.
        status: Option<i32>,
    },
}

impl SecretError {
    /// The error's identity, which callers match: `secret_store_unsupported` or
    /// `secret_store_failed`.
    pub fn code(&self) -> &'static str {
        match self {
            SecretError::Unsupported { .. } => "secret_store_unsupported",
            SecretError::Failed { .. } => "secret_store_failed",
        }
    }

    /// Every code an error of this crate can carry.
    pub const CODES: &'static [&'static str] = &["secret_store_unsupported", "secret_store_failed"];
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecretError::Unsupported { system } => write!(
                f,
                "poet-sandbox has no secret store on {system} yet: secrets and the receipt key are kept \
                 only in the macOS Keychain so far"
            ),
            SecretError::Failed {
                detail,
                status: Some(status),
            } => write!(f, "the secret store refused ({detail}, status {status})"),
            SecretError::Failed {
                detail,
                status: None,
            } => write!(f, "the secret store refused ({detail})"),
        }
    }
}

impl std::error::Error for SecretError {}

/// The store of a system that has none poet-sandbox supports yet: every call is
/// [`SecretError::Unsupported`], so a caller never falls back to a weaker place.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnsupportedStore;

impl UnsupportedStore {
    fn refuse<T>() -> Result<T, SecretError> {
        Err(SecretError::Unsupported {
            system: std::env::consts::OS,
        })
    }
}

impl SecretStore for UnsupportedStore {
    fn read(&self, _account: &str) -> Result<Option<Vec<u8>>, SecretError> {
        Self::refuse()
    }

    fn add(&self, _account: &str, _value: &[u8]) -> Result<bool, SecretError> {
        Self::refuse()
    }

    fn write(&self, _account: &str, _value: &[u8]) -> Result<bool, SecretError> {
        Self::refuse()
    }

    fn delete(&self, _account: &str) -> Result<bool, SecretError> {
        Self::refuse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unsupported_store_refuses_every_call_with_its_code() {
        let store = UnsupportedStore;
        let codes = [
            store.read("a").unwrap_err().code(),
            store.add("a", b"v").unwrap_err().code(),
            store.write("a", b"v").unwrap_err().code(),
            store.delete("a").unwrap_err().code(),
        ];
        assert!(codes.iter().all(|code| *code == "secret_store_unsupported"));
    }

    #[test]
    fn every_code_is_listed() {
        let examples = [
            SecretError::Unsupported { system: "linux" },
            SecretError::Failed {
                detail: "locked".into(),
                status: Some(-25308),
            },
        ];
        for error in examples {
            assert!(SecretError::CODES.contains(&error.code()), "{error}");
        }
    }
}

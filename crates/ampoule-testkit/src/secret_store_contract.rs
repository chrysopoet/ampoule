//! The contract of the [`SecretStore`] port (ADR 0066): the cases every adapter passes. Each case
//! uses accounts of its own, and removes what it kept.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use ampoule_secrets::SecretStore;

/// How to make, for one adapter, the store under test.
pub trait Subject {
    /// The store under test. A real one keeps its items apart from the user's, such as under a
    /// service name of the test's own.
    fn store(&self) -> Arc<dyn SecretStore>;
}

/// Writes one `#[test]` for each case of the contract, in a module `secret_store_contract`. The
/// attributes given after the subject and a `;`, such as `#[ignore = "..."]`, are put on every test.
#[macro_export]
macro_rules! secret_store_contract {
    ($subject:expr $(; $(#[$attribute:meta])*)?) => {
        mod secret_store_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::secret_store_contract::Subject {
                $subject
            }

            #[test]
            $($(#[$attribute])*)?
            fn nothing_is_kept_for_a_new_account() {
                $crate::secret_store_contract::nothing_is_kept_for_a_new_account(&subject());
            }

            #[test]
            $($(#[$attribute])*)?
            fn a_written_value_is_read_back_byte_for_byte() {
                $crate::secret_store_contract::a_written_value_is_read_back_byte_for_byte(&subject());
            }

            #[test]
            $($(#[$attribute])*)?
            fn a_write_replaces_and_says_so() {
                $crate::secret_store_contract::a_write_replaces_and_says_so(&subject());
            }

            #[test]
            $($(#[$attribute])*)?
            fn an_add_never_replaces() {
                $crate::secret_store_contract::an_add_never_replaces(&subject());
            }

            #[test]
            $($(#[$attribute])*)?
            fn of_two_adds_at_once_one_wins() {
                $crate::secret_store_contract::of_two_adds_at_once_one_wins(&subject());
            }

            #[test]
            $($(#[$attribute])*)?
            fn a_delete_removes_and_says_whether_there_was_a_value() {
                $crate::secret_store_contract::a_delete_removes_and_says_whether_there_was_a_value(
                    &subject(),
                );
            }

            #[test]
            $($(#[$attribute])*)?
            fn accounts_are_apart() {
                $crate::secret_store_contract::accounts_are_apart(&subject());
            }
        }
    };
}

/// An account no other case, test or process uses.
fn account(case: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "contract-{case}-{}-{nanos}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// Removes `accounts` from `store` when dropped, so a failed case leaves nothing behind.
struct Cleanup<'a> {
    store: &'a dyn SecretStore,
    accounts: Vec<String>,
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        for account in &self.accounts {
            let _ = self.store.delete(account);
        }
    }
}

/// A store has nothing for an account nothing was kept for, and deleting it removes nothing.
pub fn nothing_is_kept_for_a_new_account(subject: &dyn Subject) {
    let store = subject.store();
    let account = account("new");
    assert_eq!(store.read(&account).unwrap(), None);
    assert!(!store.delete(&account).unwrap());
}

/// A value of any bytes, a zero and bytes that are not UTF-8 among them, is read back as written.
pub fn a_written_value_is_read_back_byte_for_byte(subject: &dyn Subject) {
    let store = subject.store();
    let account = account("bytes");
    let _cleanup = Cleanup {
        store: &*store,
        accounts: vec![account.clone()],
    };
    let value = [b't', 0, 0xff, 0xfe, b'\n', b'k'];
    assert!(!store.write(&account, &value).unwrap());
    assert_eq!(store.read(&account).unwrap().as_deref(), Some(&value[..]));
}

/// A second write replaces the first, and says that it replaced one.
pub fn a_write_replaces_and_says_so(subject: &dyn Subject) {
    let store = subject.store();
    let account = account("replace");
    let _cleanup = Cleanup {
        store: &*store,
        accounts: vec![account.clone()],
    };
    assert!(!store.write(&account, b"first").unwrap());
    assert!(store.write(&account, b"second").unwrap());
    assert_eq!(
        store.read(&account).unwrap().as_deref(),
        Some(&b"second"[..])
    );
}

/// An add keeps a value where there is none, and leaves a kept value as it is.
pub fn an_add_never_replaces(subject: &dyn Subject) {
    let store = subject.store();
    let account = account("add");
    let _cleanup = Cleanup {
        store: &*store,
        accounts: vec![account.clone()],
    };
    assert!(store.add(&account, b"first").unwrap());
    assert!(!store.add(&account, b"second").unwrap());
    assert_eq!(
        store.read(&account).unwrap().as_deref(),
        Some(&b"first"[..])
    );
}

/// Two adds of different values to one account at once: exactly one wins, and its value is kept.
pub fn of_two_adds_at_once_one_wins(subject: &dyn Subject) {
    let store = subject.store();
    let account = account("race");
    let _cleanup = Cleanup {
        store: &*store,
        accounts: vec![account.clone()],
    };
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = [b"one".to_vec(), b"two".to_vec()]
        .into_iter()
        .map(|value| {
            let store = store.clone();
            let account = account.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                (store.add(&account, &value).unwrap(), value)
            })
        })
        .collect();
    let results: Vec<(bool, Vec<u8>)> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let winners: Vec<&Vec<u8>> = results
        .iter()
        .filter(|(won, _)| *won)
        .map(|(_, value)| value)
        .collect();
    assert_eq!(winners.len(), 1, "{results:?}");
    assert_eq!(store.read(&account).unwrap().as_ref(), Some(winners[0]));
}

/// A delete removes the value, says there was one, and a second delete says there was none.
pub fn a_delete_removes_and_says_whether_there_was_a_value(subject: &dyn Subject) {
    let store = subject.store();
    let account = account("delete");
    let _cleanup = Cleanup {
        store: &*store,
        accounts: vec![account.clone()],
    };
    store.write(&account, b"value").unwrap();
    assert!(store.delete(&account).unwrap());
    assert_eq!(store.read(&account).unwrap(), None);
    assert!(!store.delete(&account).unwrap());
}

/// What is kept for one account is not seen, changed or removed through another.
pub fn accounts_are_apart(subject: &dyn Subject) {
    let store = subject.store();
    let (a, b) = (account("a"), account("b"));
    let _cleanup = Cleanup {
        store: &*store,
        accounts: vec![a.clone(), b.clone()],
    };
    store.write(&a, b"for a").unwrap();
    assert_eq!(store.read(&b).unwrap(), None);
    store.write(&b, b"for b").unwrap();
    assert!(store.delete(&b).unwrap());
    assert_eq!(store.read(&a).unwrap().as_deref(), Some(&b"for a"[..]));
}

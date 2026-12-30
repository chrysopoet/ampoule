//! Test support for the sandbox of ampoule: fakes of its ports that fail on demand, and the
//! contracts every adapter passes. The fake program and the `Program` contract are sequester-testkit's.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

pub mod command;
pub mod disk_contract;
pub mod download;
pub mod download_contract;
pub mod egress;
pub mod egress_contract;
pub mod kept_contract;
pub mod machine_contract;
pub mod native;
pub mod scripts;
pub mod secret_store_contract;
pub mod workspace_contract;

mod disk;
mod machine;
mod secrets;

pub use disk::FakeDiskWriter;
pub use download::{FakeDownload, ServedFiles};
pub use egress::FakeEgress;
pub use machine::{FakeMachine, FAKE_BUILD, FAKE_TIER};
pub use native::FakeConfiner;
pub use scripts::write_executable;
pub use secrets::FakeSecretStore;

use std::io;

/// A [`Cloner`] that cannot clone, for the code that has to survive it: every call fails with
/// [`ampoule_sandbox::Error::WorkspaceCloneFailed`].
#[derive(Debug, Default, Clone, Copy)]
pub struct FailingCloner;

impl ampoule_sandbox::Cloner for FailingCloner {
    fn clone_workspace(
        &self,
        _source: &std::path::Path,
    ) -> Result<Box<dyn ampoule_sandbox::Workspace>, ampoule_sandbox::Error> {
        Err(ampoule_sandbox::Error::WorkspaceCloneFailed(
            io::Error::other("cannot clone"),
        ))
    }
}

#[cfg(test)]
mod fake_egress_contract {
    /// The fake, described for the contract.
    struct Fake;

    impl crate::egress_contract::Subject for Fake {
        fn egress(&self) -> Box<dyn ampoule_sandbox::Egress> {
            Box::new(crate::FakeEgress::default())
        }
        fn failing(&self) -> Box<dyn ampoule_sandbox::Egress> {
            Box::new(crate::FakeEgress {
                cannot_listen: true,
            })
        }
    }

    crate::egress_contract!(Fake);
}

#[cfg(test)]
mod failing_cloner_tests {
    use ampoule_sandbox::{Cloner, ErrorCode};

    #[test]
    fn it_fails_every_time_with_the_clone_code() {
        let error = match super::FailingCloner.clone_workspace(std::path::Path::new(".")) {
            Err(error) => error,
            Ok(_) => panic!("cloned"),
        };
        assert_eq!(error.code(), ErrorCode::WorkspaceCloneFailed);
    }
}

#[cfg(test)]
mod fake_download_contract {
    use crate::download_contract::Subject;
    use crate::FakeDownload;

    /// The fake, described for the contract: it serves the files from memory.
    struct Fake;

    impl Subject for Fake {
        fn download(
            &self,
            files: crate::ServedFiles,
        ) -> Box<dyn ampoule_packs::apk::bootstrap::Fetch> {
            Box::new(FakeDownload {
                files,
                ..FakeDownload::default()
            })
        }
    }

    crate::download_contract!(Fake);
}

#[cfg(test)]
mod fake_secret_store_contract {
    use std::sync::Arc;

    use ampoule_secrets::SecretStore;

    use crate::secret_store_contract::Subject;
    use crate::FakeSecretStore;

    /// The fake, described for the contract.
    struct Fake;

    impl Subject for Fake {
        fn store(&self) -> Arc<dyn SecretStore> {
            Arc::new(FakeSecretStore::default())
        }
    }

    crate::secret_store_contract!(Fake);

    #[test]
    fn a_refusing_store_fails_every_call_with_the_failed_code() {
        let store = FakeSecretStore::refusing();
        let codes = [
            store.read("a").unwrap_err().code(),
            store.add("a", b"v").unwrap_err().code(),
            store.write("a", b"v").unwrap_err().code(),
            store.delete("a").unwrap_err().code(),
        ];
        assert!(codes.iter().all(|code| *code == "secret_store_failed"));
    }
}

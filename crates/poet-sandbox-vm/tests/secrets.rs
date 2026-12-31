//! A workspace's secrets and the receipt key in a secret store, with the fake store, on a
//! home directory of the test's own.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use poet_sandbox_data::Locations;
use poet_sandbox_secrets::UnsupportedStore;
use poet_sandbox_testkit::FakeSecretStore;
use poet_sandbox_vm::Secrets;

/// A home with a project that is a workspace.
struct Home {
    _dir: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
}

fn home() -> Home {
    let dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    Locations::at(home.clone(), home.clone())
        .locate_or_create_workspace(&project)
        .unwrap();
    Home {
        _dir: dir,
        home,
        project,
    }
}

fn secrets(home: &Home, store: &FakeSecretStore) -> Secrets {
    Secrets::new(
        Locations::at(home.home.clone(), home.home.clone()),
        Arc::new(store.clone()),
    )
}

#[test]
fn a_secret_written_is_read_replaced_and_deleted() {
    let home = home();
    let store = FakeSecretStore::default();
    let secrets = secrets(&home, &store);
    let workspace = secrets.locations().workspace_of(&home.project).unwrap();
    assert_eq!(secrets.read(&workspace, "TOKEN").unwrap(), None);
    assert!(!secrets.write(&home.project, "TOKEN", b"one").unwrap());
    assert!(secrets.write(&home.project, "TOKEN", b"two").unwrap());
    assert_eq!(
        secrets.read(&workspace, "TOKEN").unwrap(),
        Some(b"two".to_vec())
    );
    // The account names the workspace's id and the secret, never its value.
    let accounts = store.accounts();
    assert_eq!(accounts.len(), 1);
    assert!(accounts[0].ends_with("/secret/TOKEN"), "{accounts:?}");
    assert!(secrets.delete(&home.project, "TOKEN").unwrap());
    assert!(!secrets.delete(&home.project, "TOKEN").unwrap());
    assert!(store.accounts().is_empty());
}

#[test]
fn a_name_or_a_value_the_sandbox_would_refuse_is_refused_before_the_store() {
    let home = home();
    let store = FakeSecretStore::default();
    let secrets = secrets(&home, &store);
    for (name, value) in [("bad name", &b"v"[..]), ("../T", b"v"), ("TOKEN", b"")] {
        let error = secrets.write(&home.project, name, value).unwrap_err();
        assert_eq!(error.code(), "policy_invalid", "{name}");
    }
    assert!(store.accounts().is_empty());
}

#[test]
fn a_folder_with_no_workspace_is_refused() {
    let home = home();
    let store = FakeSecretStore::default();
    let secrets = secrets(&home, &store);
    let elsewhere = home.home.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let error = secrets.write(&elsewhere, "TOKEN", b"v").unwrap_err();
    assert_eq!(error.code(), "no_workspace");
}

#[test]
fn the_receipt_key_is_made_once_and_found_after() {
    let home = home();
    let store = FakeSecretStore::default();
    let first = secrets(&home, &store);
    assert!(first.find_receipt_key().unwrap().is_none());
    let key = first.receipt_key().unwrap();
    // Another value over the same store finds the same key.
    let again = secrets(&home, &store);
    assert_eq!(
        again.find_receipt_key().unwrap().unwrap().public_key(),
        key.public_key()
    );
    assert_eq!(again.receipt_key().unwrap().public_key(), key.public_key());
}

#[test]
fn a_store_that_refuses_or_is_not_there_keeps_its_code() {
    let home = home();
    let refusing = secrets(&home, &FakeSecretStore::refusing());
    assert_eq!(
        refusing.receipt_key().unwrap_err().code(),
        "secret_store_failed"
    );
    assert_eq!(
        refusing
            .write(&home.project, "TOKEN", b"v")
            .unwrap_err()
            .code(),
        "secret_store_failed"
    );
    let missing = Secrets::new(
        Locations::at(home.home.clone(), home.home.clone()),
        Arc::new(UnsupportedStore),
    );
    assert_eq!(
        missing.receipt_key().unwrap_err().code(),
        "secret_store_unsupported"
    );
}

/// A store that refuses while a policy's secret is read is reported as the store's refusal, not as
/// a policy that is not valid. The VM sandbox is offered on macOS on Apple silicon only.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn a_refused_secret_read_is_the_stores_error_not_the_policys() {
    let home = home();
    // The runner's file is there; nothing runs it here.
    let runner = home.home.join("poet-sandbox-vm-runner");
    std::fs::write(&runner, b"").unwrap();
    let vm = poet_sandbox_vm::Vm::new(
        secrets(&home, &FakeSecretStore::refusing()),
        runner,
        Arc::default(),
    );
    let file = poet_sandbox_policy::PolicyFile {
        network: poet_sandbox_policy::parse(
            "memory_mib = 1\ncpus = 1\nhosts = [\"api.example.com\"]\n\
             [[secrets]]\nname = \"TOKEN\"\nhosts = [\"api.example.com\"]\n",
        )
        .unwrap()
        .network,
        ..poet_sandbox_policy::default_file(2)
    };
    let error = match vm.prepare(
        &home.project,
        file,
        &poet_sandbox_policy::Source::Default,
        &|_| {},
    ) {
        Err(error) => error,
        Ok(_) => panic!("prepared with a refusing store"),
    };
    assert_eq!(error.code(), "secret_store_failed");
}

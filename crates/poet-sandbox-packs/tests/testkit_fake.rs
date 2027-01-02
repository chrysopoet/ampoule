//! The fake project passes the contract it offers, and fails on demand.

use poet_sandbox_packs::core::{needs, Pin, ProjectFiles, Read};
use poet_sandbox_packs::testkit::FakeProject;

#[test]
fn the_fake_passes_the_contract() {
    poet_sandbox_packs::testkit::contract::project_files(|files| {
        let project = files
            .iter()
            .fold(FakeProject::new(), |p, (name, bytes)| p.with(name, bytes));
        (project, ())
    });
}

#[test]
fn an_unreadable_file_gives_an_unread_pin() {
    let project = FakeProject::new().unreadable("go.mod");
    assert_eq!(project.read("go.mod"), Read::Unreadable);
    assert_eq!(needs(&project)[0].pin, Pin::Unread);
}

#[test]
fn the_fake_store_passes_the_store_contract() {
    poet_sandbox_packs::testkit::store_contract(&poet_sandbox_packs::testkit::FakeStore::new());
}

#[test]
fn the_fake_store_fails_to_write_a_tree_on_demand() {
    use poet_sandbox_packs::core::{Store, StoreError};
    let store = poet_sandbox_packs::testkit::FakeStore::tree_failing(StoreError::FolderIgnoresCase);
    let into = std::env::temp_dir().join(format!("poet-packs-fake-tree-{}", std::process::id()));
    assert_eq!(
        store.write_tree(&[0; 32], &into),
        Err(StoreError::FolderIgnoresCase)
    );
    assert!(into.symlink_metadata().is_err());
}

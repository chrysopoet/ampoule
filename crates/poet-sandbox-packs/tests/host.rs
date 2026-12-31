//! The host on the machine (ADR f4mr): a folder's digest is the one the store keeps it under, and a
//! folder that is not there is no answer.

use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::host as potion_host;
use poet_sandbox_packs::store as potion_store;
use potion::{Host, Kind, Store};
use potion_host::{digest_of, FolderHost};
use potion_store::FolderStore;

fn tree(root: &std::path::Path) {
    std::fs::create_dir_all(root.join("rustup/toolchains/1.100.1/bin")).unwrap();
    std::fs::write(root.join("rustup/toolchains/1.100.1/bin/rustc"), b"rustc").unwrap();
    std::fs::write(root.join("cargo-env"), b"PATH=x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("rustup/toolchains/1.100.1/bin/rustc", root.join("rustc")).unwrap();
}

#[test]
fn a_folders_digest_is_the_one_the_store_keeps_it_under() {
    let folder = tempfile::tempdir().unwrap();
    tree(folder.path());
    let store_dir = tempfile::tempdir().unwrap();
    let kept = FolderStore::new(store_dir.path())
        .keep(folder.path())
        .unwrap();
    assert_eq!(digest_of(folder.path()).unwrap(), kept);

    let host = FolderHost::new().with(Kind::Rust, "1.100.1", "aarch64", folder.path());
    let found = host
        .find(Kind::Rust, "1.100.1", "aarch64")
        .expect("the named folder");
    assert_eq!(found.digest, kept);
    assert_eq!(found.folder, folder.path());
    assert!(
        host.find(Kind::Rust, "1.100.1", "x86_64").is_none(),
        "another arch is not named"
    );
    assert!(host.find(Kind::Go, "1.100.1", "aarch64").is_none());
}

#[test]
fn a_changed_file_changes_the_digest() {
    let folder = tempfile::tempdir().unwrap();
    tree(folder.path());
    let before = digest_of(folder.path()).unwrap();
    std::fs::write(folder.path().join("cargo-env"), b"PATH=y").unwrap();
    assert_ne!(digest_of(folder.path()).unwrap(), before);
}

#[test]
fn a_folder_that_is_not_there_is_no_answer() {
    let gone = tempfile::tempdir().unwrap().path().join("gone");
    let host = FolderHost::new().with(Kind::Rust, "1.100.1", "aarch64", &gone);
    assert!(host.find(Kind::Rust, "1.100.1", "aarch64").is_none());
}

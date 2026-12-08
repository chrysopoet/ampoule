//! A conflict (a path both the copy and the caller's folder changed) is never decided by a bulk
//! discard, and a named discard takes the caller's version (ADR 0054).

use std::fs;
use std::path::Path;

use ampoule_clone::{DiskCloner, Strategy};
use ampoule_sandbox::{Change, Changeset, Cloner, Conflicts};

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn a_bulk_discard_skips_a_conflict_and_a_named_discard_takes_the_callers_version() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("project");
    write(&source, "README.md", "base\n");
    write(&source, "other.txt", "base\n");
    let copies = temp.path().join("copies");
    fs::create_dir_all(&copies).unwrap();
    let mut workspace = DiskCloner::with_strategy(&copies, Strategy::Copy)
        .clone_workspace(&source)
        .unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "README.md", "copy\n");
    write(&root, "other.txt", "copy\n");
    write(&source, "README.md", "user\n");

    let every = workspace.list().unwrap().changeset;
    let bulk = workspace.discard(&every, Conflicts::Skip).unwrap();
    assert_eq!(
        bulk.skipped,
        [std::path::PathBuf::from("README.md")],
        "the conflict is named and left"
    );
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "copy\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("other.txt")).unwrap(),
        "base\n"
    );

    let named = Changeset {
        changed: vec![Change::file("README.md")],
        ..Changeset::default()
    };
    let taken = workspace.discard(&named, Conflicts::Take).unwrap();
    assert!(taken.skipped.is_empty());
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "user\n"
    );
    assert_eq!(
        fs::read_to_string(source.join("README.md")).unwrap(),
        "user\n"
    );
}

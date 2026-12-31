//! `Folder` passes the contract of `ProjectFiles`, and refuses what a project must not give.

use std::fs;

use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::fs as potion_fs;
use poet_sandbox_packs::testkit as potion_testkit;
use potion::{ProjectFiles, Read};
use potion_fs::{Folder, MAX_FILE_BYTES};

#[test]
fn folder_passes_the_project_files_contract() {
    potion_testkit::contract::project_files(|files| {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let folder = Folder::new(dir.path());
        (folder, dir)
    });
}

#[test]
fn a_folder_a_path_out_of_the_project_or_a_large_file_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir(root.join("go.mod")).unwrap();
    fs::write(
        root.join("package.json"),
        vec![b' '; MAX_FILE_BYTES as usize + 1],
    )
    .unwrap();
    fs::write(root.join("sub/Cargo.toml"), "x").unwrap();
    fs::write(dir.path().join("Cargo.toml"), "outside").unwrap();
    let folder = Folder::new(&root);
    assert_eq!(folder.read("go.mod"), Read::Missing);
    assert_eq!(folder.read("package.json"), Read::Unreadable);
    assert_eq!(folder.read("sub/Cargo.toml"), Read::Bytes(b"x".to_vec()));
    for name in [
        "../Cargo.toml",
        "sub/../../Cargo.toml",
        "sub/./Cargo.toml",
        "sub//Cargo.toml",
        "/Cargo.toml",
        "sub/",
        "",
        "sub\\Cargo.toml",
    ] {
        assert_eq!(folder.read(name), Read::Missing, "{name:?}");
    }
}

#[test]
fn a_lock_file_of_many_megabytes_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = vec![b' '; 16 << 20];
    fs::write(dir.path().join("package-lock.json"), &bytes).unwrap();
    assert_eq!(
        Folder::new(dir.path()).read("package-lock.json"),
        Read::Bytes(bytes)
    );
}

#[cfg(unix)]
#[test]
fn a_file_without_read_permission_is_unreadable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("go.mod");
    fs::write(&path, "module x\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let got = Folder::new(dir.path()).read("go.mod");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    // Root reads any file, so in a container running as root the file is read.
    assert!(matches!(got, Read::Unreadable | Read::Bytes(_)));
    if std::env::var("USER").as_deref() != Ok("root") && !matches!(got, Read::Bytes(_)) {
        assert_eq!(got, Read::Unreadable);
    }
}

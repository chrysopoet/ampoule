//! The tree digest, carboy's root digest of the folder: what changes it, what does not, and what it
//! refuses. Unix only: a guest image is a Linux tree, and Windows has no digest of one.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use ampoule_image::{tree_digest, TreeImages};
use ampoule_sandbox::{ErrorCode, Images};

fn write(path: &Path, text: &str, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A small tree: a file, a file in a folder, an empty folder and a link, with fixed modes.
fn tree(root: &Path) {
    write(&root.join("one"), "one", 0o644);
    write(&root.join("dir/two"), "two", 0o755);
    fs::create_dir_all(root.join("empty")).unwrap();
    symlink("one", root.join("link")).unwrap();
    for dir in [root.join("dir"), root.join("empty"), root.to_path_buf()] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// The value is carboy's root digest of the tree, checked against the image carboy writes of it
/// (the next test), so a change of carboy's format shows here.
#[test]
fn the_digest_of_a_fixed_tree_is_pinned_so_the_format_cannot_change_unseen() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    assert_eq!(
        tree_digest(dir.path()).unwrap(),
        "8e823f8f111b250e861683057b5aeced1a1123d0285f4c3cb4d887769b33aba0"
    );
}

/// ADR cz6e: the digest a run checks is the root digest of the image carboy writes of the folder.
#[test]
fn the_digest_is_the_root_digest_of_carboys_image_of_the_folder() {
    let (dir, images) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = dir.path().join("root");
    tree(&root);
    write(&root.join("dir/deeper/three"), "three", 0o600);
    let image = images.path().join("root.img");
    carboy_fs::snapshot(&carboy_walk::DirSource::new(&root), &image).unwrap();
    let mapped = carboy_fs::MappedImage::open(&image).unwrap();
    let hex: String = mapped
        .image()
        .digest()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(tree_digest(&root).unwrap(), hex);
}

#[test]
fn creation_order_and_times_do_not_change_the_digest() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    tree(a.path());
    // Another order, and other modification times.
    symlink("one", b.path().join("link")).unwrap();
    fs::create_dir_all(b.path().join("empty")).unwrap();
    write(&b.path().join("dir/two"), "two", 0o755);
    write(&b.path().join("one"), "one", 0o644);
    for dir in [
        b.path().join("dir"),
        b.path().join("empty"),
        b.path().to_path_buf(),
    ] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::process::Command::new("touch")
        .args(["-t", "200001010000"])
        .arg(b.path().join("one"))
        .status()
        .unwrap();
    assert_eq!(
        tree_digest(a.path()).unwrap(),
        tree_digest(b.path()).unwrap()
    );
}

#[test]
fn each_kind_of_change_changes_the_digest_and_undoing_it_restores_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    tree(root);
    let first = tree_digest(root).unwrap();
    type Step<'a> = Box<dyn Fn() + 'a>;
    let changes: Vec<(&str, Step, Step)> = vec![
        (
            "one changed byte",
            Box::new(|| fs::write(root.join("one"), "One").unwrap()),
            Box::new(|| fs::write(root.join("one"), "one").unwrap()),
        ),
        (
            "a renamed file",
            Box::new(|| fs::rename(root.join("dir/two"), root.join("dir/too")).unwrap()),
            Box::new(|| fs::rename(root.join("dir/too"), root.join("dir/two")).unwrap()),
        ),
        (
            "a changed mode",
            Box::new(|| {
                fs::set_permissions(root.join("one"), fs::Permissions::from_mode(0o600)).unwrap()
            }),
            Box::new(|| {
                fs::set_permissions(root.join("one"), fs::Permissions::from_mode(0o644)).unwrap()
            }),
        ),
        (
            "a new empty folder",
            Box::new(|| fs::create_dir(root.join("more")).unwrap()),
            Box::new(|| fs::remove_dir(root.join("more")).unwrap()),
        ),
        (
            "a link to another target",
            Box::new(|| {
                fs::remove_file(root.join("link")).unwrap();
                symlink("dir/two", root.join("link")).unwrap();
            }),
            Box::new(|| {
                fs::remove_file(root.join("link")).unwrap();
                symlink("one", root.join("link")).unwrap();
            }),
        ),
        (
            "a file that becomes a link",
            Box::new(|| {
                fs::remove_file(root.join("one")).unwrap();
                symlink("dir/two", root.join("one")).unwrap();
            }),
            Box::new(|| {
                fs::remove_file(root.join("one")).unwrap();
                write(&root.join("one"), "one", 0o644);
            }),
        ),
    ];
    for (name, change, undo) in changes {
        change();
        assert_ne!(
            tree_digest(root).unwrap(),
            first,
            "{name} did not change it"
        );
        undo();
        assert_eq!(
            tree_digest(root).unwrap(),
            first,
            "undoing {name} did not restore it"
        );
    }
}

#[test]
fn a_path_that_is_not_a_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("file"), "x", 0o644);
    assert!(tree_digest(&dir.path().join("file")).is_err());
    assert!(tree_digest(&dir.path().join("none")).is_err());
    symlink(dir.path(), dir.path().join("to-folder")).unwrap();
    assert!(
        tree_digest(&dir.path().join("to-folder")).is_err(),
        "a link to a folder is not the folder"
    );
}

/// A socket is counted as a node, as carboy's image holds one: the digest changes with it.
#[test]
fn a_socket_in_the_tree_is_counted_as_a_node() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let without = tree_digest(dir.path()).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(dir.path().join("sock")).unwrap();
    let with = tree_digest(dir.path()).unwrap();
    assert_ne!(with, without);
}

#[test]
fn the_adapter_answers_the_digest_and_an_unreadable_image_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    assert_eq!(
        TreeImages.digest(dir.path()).unwrap(),
        tree_digest(dir.path()).unwrap()
    );
    let error = TreeImages.digest(&dir.path().join("none")).unwrap_err();
    assert_eq!(error.code(), ErrorCode::SandboxUnavailable);
}

#[test]
fn many_files_give_the_same_digest_however_the_threads_share_them() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for i in 0..300 {
        write(
            &a.path().join(format!("d{}/f{i}", i % 7)),
            &i.to_string(),
            0o644,
        );
    }
    for i in (0..300).rev() {
        write(
            &b.path().join(format!("d{}/f{i}", i % 7)),
            &i.to_string(),
            0o644,
        );
    }
    assert_eq!(
        tree_digest(a.path()).unwrap(),
        tree_digest(b.path()).unwrap()
    );
}

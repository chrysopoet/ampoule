//! The stamp of a checked image: when it is used, and when the folder is hashed again.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ampoule_image::{fingerprint, stamp_path, tree_digest, StampedImages};
use ampoule_sandbox::Images;

fn image(root: &Path) -> std::path::PathBuf {
    let image = root.join("rootfs");
    fs::create_dir_all(image.join("etc")).unwrap();
    fs::write(image.join("etc/os-release"), "one").unwrap();
    image
}

#[test]
fn the_first_check_hashes_the_folder_and_writes_a_stamp_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let image = image(dir.path());
    let digest = StampedImages.digest(&image).unwrap();
    assert_eq!(digest, tree_digest(&image).unwrap());
    let stamp = fs::read_to_string(stamp_path(&image)).unwrap();
    assert!(stamp.contains(&digest));
    assert!(stamp.contains(&fingerprint(&image).unwrap()));
    assert_eq!(stamp_path(&image), dir.path().join("rootfs.checked"));
    assert_eq!(
        tree_digest(&image).unwrap(),
        digest,
        "the stamp is not in the tree"
    );
}

#[test]
fn a_stamp_for_the_folder_as_it_is_is_believed_without_hashing() {
    let dir = tempfile::tempdir().unwrap();
    let image = image(dir.path());
    StampedImages.digest(&image).unwrap();
    // A stamp that records another digest for this very fingerprint shows the stamp is what answers.
    let recorded = "f".repeat(64);
    fs::write(
        stamp_path(&image),
        format!(
            "ampoule-image-stamp-2\n{}\n{recorded}\n",
            fingerprint(&image).unwrap()
        ),
    )
    .unwrap();
    assert_eq!(StampedImages.digest(&image).unwrap(), recorded);
}

/// A stamp of version 1 holds the tree digest that carboy's replaced, so it is not believed, even
/// for the folder as it is.
#[test]
fn a_stamp_of_the_digest_before_carboys_is_not_believed() {
    let dir = tempfile::tempdir().unwrap();
    let image = image(dir.path());
    fs::write(
        stamp_path(&image),
        format!(
            "ampoule-image-stamp-1\n{}\n{}\n",
            fingerprint(&image).unwrap(),
            "f".repeat(64)
        ),
    )
    .unwrap();
    assert_eq!(
        StampedImages.digest(&image).unwrap(),
        tree_digest(&image).unwrap()
    );
}

#[test]
fn a_changed_file_with_its_size_and_times_put_back_is_hashed_again() {
    let dir = tempfile::tempdir().unwrap();
    let image = image(dir.path());
    let first = StampedImages.digest(&image).unwrap();
    let file = image.join("etc/os-release");
    let modified = fs::metadata(&file).unwrap().modified().unwrap();
    fs::write(&file, "two").unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let second = StampedImages.digest(&image).unwrap();
    assert_ne!(second, first);
    assert_eq!(second, tree_digest(&image).unwrap());
}

#[test]
fn a_changed_mode_and_a_new_file_are_hashed_again() {
    let dir = tempfile::tempdir().unwrap();
    let image = image(dir.path());
    let first = StampedImages.digest(&image).unwrap();
    fs::set_permissions(
        image.join("etc/os-release"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let second = StampedImages.digest(&image).unwrap();
    assert_ne!(second, first);
    fs::write(image.join("etc/new"), "").unwrap();
    assert_ne!(StampedImages.digest(&image).unwrap(), second);
}

#[test]
fn a_copy_of_the_folder_has_another_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let image = image(dir.path());
    let copy = dir.path().join("copy");
    let copied = std::process::Command::new("cp")
        .args(["-R", "-p"])
        .arg(&image)
        .arg(&copy)
        .status()
        .unwrap();
    assert!(copied.success());
    assert_eq!(tree_digest(&copy).unwrap(), tree_digest(&image).unwrap());
    assert_ne!(fingerprint(&copy).unwrap(), fingerprint(&image).unwrap());
}

#[test]
fn a_broken_stamp_is_ignored_and_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let image = image(dir.path());
    for broken in [
        "",
        "not a stamp",
        "ampoule-image-stamp-2\nfingerprint\nnot-a-digest\n",
    ] {
        fs::write(stamp_path(&image), broken).unwrap();
        assert_eq!(
            StampedImages.digest(&image).unwrap(),
            tree_digest(&image).unwrap()
        );
    }
    let stamp = fs::read_to_string(stamp_path(&image)).unwrap();
    assert!(stamp.starts_with("ampoule-image-stamp-2\n"));
}

#[test]
fn a_folder_that_cannot_be_read_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let error = StampedImages.digest(&dir.path().join("none")).unwrap_err();
    assert_eq!(error.code(), ampoule_sandbox::ErrorCode::SandboxUnavailable);
}

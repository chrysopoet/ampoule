//! The contract of the [`DiskWriter`] port: the cases every adapter passes. They
//! check what any disk writer promises and need no reader of the image: the same folder gives the
//! same bytes, image and sidecar, the digests are the SHA-256 of the files, the times of the folder
//! do not count, symlinks are kept, special files are skipped and counted, a name that is not UTF-8
//! is refused, and a failure leaves nothing.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use ampoule_sandbox::{sidecar_path, DiskWriter, Error};
use sha2::{Digest, Sha256};

/// How to make, for one adapter, the writer under test.
pub trait Subject {
    /// The writer under test.
    fn writer(&self) -> Box<dyn DiskWriter>;
}

/// Writes one `#[test]` for each case of the contract, in a module `disk_contract`.
#[macro_export]
macro_rules! disk_contract {
    ($subject:expr) => {
        mod disk_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::disk_contract::Subject {
                $subject
            }

            #[test]
            fn the_same_folder_gives_the_same_bytes() {
                $crate::disk_contract::the_same_folder_gives_the_same_bytes(&subject());
            }

            #[test]
            fn the_times_of_the_folder_do_not_change_the_bytes() {
                $crate::disk_contract::the_times_of_the_folder_do_not_change_the_bytes(&subject());
            }

            #[test]
            fn another_folder_gives_another_digest() {
                $crate::disk_contract::another_folder_gives_another_digest(&subject());
            }

            #[test]
            fn the_digest_is_the_sha256_of_the_file_and_the_size_is_its_length() {
                $crate::disk_contract::the_digest_is_the_sha256_of_the_file_and_the_size_is_its_length(&subject());
            }

            #[test]
            #[cfg(unix)]
            fn symlinks_and_nested_folders_are_kept_without_error() {
                $crate::disk_contract::symlinks_and_nested_folders_are_kept_without_error(&subject());
            }

            #[test]
            #[cfg(unix)]
            fn a_pipe_and_a_socket_are_kept_as_nodes_and_nothing_is_skipped() {
                $crate::disk_contract::a_pipe_and_a_socket_are_kept_as_nodes_and_nothing_is_skipped(&subject());
            }

            #[test]
            #[cfg(unix)]
            fn a_name_that_is_not_utf8_is_refused() {
                $crate::disk_contract::a_name_that_is_not_utf8_is_refused(&subject());
            }

            #[test]
            fn a_failure_leaves_no_image() {
                $crate::disk_contract::a_failure_leaves_no_image(&subject());
            }

            #[test]
            fn a_set_cancel_stops_the_write_and_leaves_no_image() {
                $crate::disk_contract::a_set_cancel_stops_the_write_and_leaves_no_image(&subject());
            }

            #[test]
            #[cfg(unix)]
            fn a_folder_is_measured_by_its_files_and_their_sizes() {
                $crate::disk_contract::a_folder_is_measured_by_its_files_and_their_sizes(&subject());
            }

            #[test]
            fn an_unreadable_folder_cannot_be_measured() {
                $crate::disk_contract::an_unreadable_folder_cannot_be_measured(&subject());
            }

            #[test]
            #[cfg(unix)]
            fn an_image_is_readable_by_its_owner_only() {
                $crate::disk_contract::an_image_is_readable_by_its_owner_only(&subject());
            }

            #[test]
            fn an_image_that_is_there_is_replaced() {
                $crate::disk_contract::an_image_that_is_there_is_replaced(&subject());
            }
        }
    };
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a folder");
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("folders");
        fs::write(path, text).expect("a file");
    }
    dir
}

/// The same folder written twice gives the same bytes and the same digest.
pub fn the_same_folder_gives_the_same_bytes(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("a.txt", "one"), ("sub/b.txt", "two")]);
    let out = tempfile::tempdir().expect("a folder");
    let first = writer
        .write(
            source.path(),
            &out.path().join("1.img"),
            &AtomicBool::new(false),
        )
        .expect("a first image");
    let second = writer
        .write(
            source.path(),
            &out.path().join("2.img"),
            &AtomicBool::new(false),
        )
        .expect("a second image");
    assert_eq!(first, second);
    for path in ["1.img", "1.img.sidecar"] {
        let other = path.replace('1', "2");
        assert_eq!(
            fs::read(out.path().join(path)).expect("read"),
            fs::read(out.path().join(other)).expect("read"),
            "{path}"
        );
    }
}

/// A folder whose files were written at other times gives the same bytes: the disk holds no
/// times, so its digest names what the folder holds.
pub fn the_times_of_the_folder_do_not_change_the_bytes(subject: &dyn Subject) {
    let writer = subject.writer();
    let one = folder(&[("a.txt", "one"), ("sub/b.txt", "two")]);
    let two = folder(&[("a.txt", "one"), ("sub/b.txt", "two")]);
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    for path in ["a.txt", "sub/b.txt"] {
        fs::File::options()
            .write(true)
            .open(two.path().join(path))
            .and_then(|file| file.set_modified(old))
            .expect("a time set");
    }
    let out = tempfile::tempdir().expect("a folder");
    let never = AtomicBool::new(false);
    let a = writer
        .write(one.path(), &out.path().join("1.img"), &never)
        .expect("image");
    let b = writer
        .write(two.path(), &out.path().join("2.img"), &never)
        .expect("image");
    assert_eq!(a, b);
}

/// A folder that differs in one byte of one file gives another digest.
pub fn another_folder_gives_another_digest(subject: &dyn Subject) {
    let writer = subject.writer();
    let (one, two) = (folder(&[("a.txt", "one")]), folder(&[("a.txt", "two")]));
    let out = tempfile::tempdir().expect("a folder");
    let a = writer
        .write(
            one.path(),
            &out.path().join("1.img"),
            &AtomicBool::new(false),
        )
        .expect("image");
    let b = writer
        .write(
            two.path(),
            &out.path().join("2.img"),
            &AtomicBool::new(false),
        )
        .expect("image");
    assert_ne!(a.digest, b.digest);
}

/// `digest` is the SHA-256 of the image file and `bytes` its length.
pub fn the_digest_is_the_sha256_of_the_file_and_the_size_is_its_length(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("a.txt", "one")]);
    let out = tempfile::tempdir().expect("a folder");
    let image = out.path().join("1.img");
    let made = writer
        .write(source.path(), &image, &AtomicBool::new(false))
        .expect("an image");
    let bytes = fs::read(&image).expect("read");
    assert_eq!(made.digest, sha256_hex(&bytes));
    assert_eq!(made.bytes, bytes.len() as u64);
    assert_eq!(made.digest.len(), 64);
    let sidecar = fs::read(sidecar_path(&image)).expect("the sidecar is beside the image");
    assert_eq!(made.sidecar_digest, sha256_hex(&sidecar));
    assert_eq!(made.sidecar_bytes, sidecar.len() as u64);
}

/// A symlink (also a dangling one) and nested folders are accepted and nothing is skipped.
#[cfg(unix)]
pub fn symlinks_and_nested_folders_are_kept_without_error(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("bin/tool", "x"), ("lib/deep/er/file", "y")]);
    std::os::unix::fs::symlink("tool", source.path().join("bin/link")).expect("a link");
    std::os::unix::fs::symlink("/nowhere", source.path().join("dangling")).expect("a link");
    let out = tempfile::tempdir().expect("a folder");
    let made = writer
        .write(
            source.path(),
            &out.path().join("1.img"),
            &AtomicBool::new(false),
        )
        .expect("an image");
    assert_eq!(made.skipped, 0);
}

/// A named pipe and a socket are kept in the image as nodes of their kind, so nothing is skipped;
/// a device, which a test cannot make, is still left out and counted.
#[cfg(unix)]
pub fn a_pipe_and_a_socket_are_kept_as_nodes_and_nothing_is_skipped(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("a.txt", "one")]);
    let status = std::process::Command::new("mkfifo")
        .arg(source.path().join("pipe"))
        .status()
        .expect("mkfifo");
    assert!(status.success());
    let _socket =
        std::os::unix::net::UnixListener::bind(source.path().join("sock")).expect("a socket");
    let out = tempfile::tempdir().expect("a folder");
    let made = writer
        .write(
            source.path(),
            &out.path().join("1.img"),
            &AtomicBool::new(false),
        )
        .expect("an image");
    assert_eq!(made.skipped, 0);
}

/// A name that is not UTF-8 is [`Error::GrantEntryUnsupported`], and no image is left.
#[cfg(unix)]
pub fn a_name_that_is_not_utf8_is_refused(subject: &dyn Subject) {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let writer = subject.writer();
    let source = folder(&[("a.txt", "one")]);
    // Some file systems (APFS) refuse such a name: the case then has nothing to check.
    if fs::write(source.path().join(OsStr::from_bytes(b"bad-\xff-name")), "x").is_err() {
        return;
    }
    let out = tempfile::tempdir().expect("a folder");
    let image = out.path().join("1.img");
    match writer.write(source.path(), &image, &AtomicBool::new(false)) {
        Err(Error::GrantEntryUnsupported { entry, .. }) => {
            assert!(entry.as_os_str().as_bytes().ends_with(b"bad-\xff-name"));
        }
        other => panic!("expected GrantEntryUnsupported, got {other:?}"),
    }
    assert!(!image.exists());
    assert!(!sidecar_path(&image).exists());
}

/// A folder that cannot be read and an image path that cannot be made are
/// [`Error::GrantImageFailed`], and nothing is left at the image's path.
pub fn a_failure_leaves_no_image(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("a.txt", "one")]);
    let out = tempfile::tempdir().expect("a folder");
    let image = out.path().join("no-such-folder").join("1.img");
    assert!(matches!(
        writer.write(source.path(), &image, &AtomicBool::new(false)),
        Err(Error::GrantImageFailed(_))
    ));
    assert!(!image.exists());
    let missing = out.path().join("not-there");
    let image = out.path().join("2.img");
    assert!(matches!(
        writer.write(&missing, &image, &AtomicBool::new(false)),
        Err(Error::GrantImageFailed(_))
    ));
    assert!(!image.exists());
    assert_eq!(
        fs::read_dir(out.path()).expect("list").count(),
        0,
        "no half-written file is left"
    );
}

/// Once the cancel flag is set, the write stops: it returns [`Error::Interrupted`] and nothing is
/// left at the image's path.
pub fn a_set_cancel_stops_the_write_and_leaves_no_image(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("a.txt", "one"), ("sub/b.txt", "two")]);
    let out = tempfile::tempdir().expect("a folder");
    let image = out.path().join("1.img");
    let cancel = AtomicBool::new(true);
    assert!(matches!(
        writer.write(source.path(), &image, &cancel),
        Err(Error::Interrupted)
    ));
    assert!(!image.exists());
    assert_eq!(
        fs::read_dir(out.path()).expect("list").count(),
        0,
        "no half-written file is left"
    );
}

/// An image file and a sidecar that are there are replaced.
pub fn an_image_that_is_there_is_replaced(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("a.txt", "one")]);
    let out = tempfile::tempdir().expect("a folder");
    let image: &Path = &out.path().join("1.img");
    fs::write(image, "old").expect("an old file");
    fs::write(sidecar_path(image), "old").expect("an old sidecar");
    let made = writer
        .write(source.path(), image, &AtomicBool::new(false))
        .expect("an image");
    assert_eq!(made.digest, sha256_hex(&fs::read(image).expect("read")));
    assert_eq!(
        made.sidecar_digest,
        sha256_hex(&fs::read(sidecar_path(image)).expect("read"))
    );
}

/// `measure` counts the regular files at any depth and adds their sizes; links, folders and pipes
/// are not files.
#[cfg(unix)]
pub fn a_folder_is_measured_by_its_files_and_their_sizes(subject: &dyn Subject) {
    let writer = subject.writer();
    let source = folder(&[("a.txt", "12345"), ("sub/b.txt", "123"), ("sub/deep/c", "")]);
    std::os::unix::fs::symlink("a.txt", source.path().join("link")).expect("a link");
    let stats = writer.measure(source.path()).expect("stats");
    assert_eq!((stats.files, stats.bytes), (3, 8));
    let empty = tempfile::tempdir().expect("a folder");
    let stats = writer.measure(empty.path()).expect("stats");
    assert_eq!((stats.files, stats.bytes), (0, 0));
}

/// A folder that is not there is [`Error::GrantImageFailed`].
pub fn an_unreadable_folder_cannot_be_measured(subject: &dyn Subject) {
    let writer = subject.writer();
    let out = tempfile::tempdir().expect("a folder");
    assert!(matches!(
        writer.measure(&out.path().join("not-there")),
        Err(Error::GrantImageFailed(_))
    ));
}

/// The image holds a copy of a granted folder, so no other user may read it.
#[cfg(unix)]
pub fn an_image_is_readable_by_its_owner_only(subject: &dyn Subject) {
    use std::os::unix::fs::PermissionsExt;
    let writer = subject.writer();
    let source = folder(&[("a.txt", "secret")]);
    let out = tempfile::tempdir().expect("a folder");
    let image = out.path().join("1.img");
    writer
        .write(source.path(), &image, &AtomicBool::new(false))
        .expect("an image");
    for path in [image.clone(), sidecar_path(&image)] {
        let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "the mode of {} is {mode:o}",
            path.display()
        );
    }
}

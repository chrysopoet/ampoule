//! The store's contract, on the machine: keeping a folder gives its digest, keeping it again keeps
//! one pack, and a pack that does not check out is refused (ADR f4mr, decision 4).

use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::host as potion_host;
use poet_sandbox_packs::store as potion_store;
use poet_sandbox_packs::testkit as potion_testkit;
use poet_vm_image as carboy;
use poet_vm_layer as carboy_fs;
use poet_vm_testkit::image as carboy_testkit;
use potion::{Store, StoreError};
use potion_store::FolderStore;

fn folder_with(dir: &std::path::Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

#[test]
fn direct_reuse_checks_contents_even_with_an_intact_header() {
    let dir = tempfile::tempdir().unwrap();
    let store = FolderStore::new(dir.path().join("store"));
    let src = dir.path().join("src");
    let payload = "kept executable with a distinct marker";
    folder_with(&src, &[("bin/tool", payload)]);
    let digest = store.keep(&src).unwrap();
    let path = store.image_path(&digest);
    {
        let mapped = store.verified_image(&digest).unwrap();
        let image = mapped.image();
        let entry = image.find(b"bin/tool").unwrap().unwrap();
        assert_eq!(image.content(&entry).unwrap(), payload.as_bytes());
    }
    let mut bytes = std::fs::read(&path).unwrap();
    let offset = bytes
        .windows(payload.len())
        .position(|w| w == payload.as_bytes())
        .unwrap();
    bytes[offset] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    assert!(matches!(
        store.verified_image(&digest),
        Err(StoreError::Corrupt)
    ));
    std::fs::remove_file(path).unwrap();
    assert!(matches!(
        store.verified_image(&digest),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn a_folder_is_kept_under_its_digest_and_checks_out() {
    let root = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    folder_with(
        src.path(),
        &[("bin/rustc", "rustc"), ("lib/std.rlib", "std")],
    );
    let store = FolderStore::new(root.path().join("store"));
    let digest = store.keep(src.path()).expect("keeps");
    assert!(store.image_path(&digest).is_file());
    assert!(store.check(&digest).is_ok());
}

#[test]
fn two_folders_with_the_same_contents_give_one_digest_and_one_image() {
    let root = tempfile::tempdir().unwrap();
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    folder_with(a.path(), &[("x", "1")]);
    folder_with(b.path(), &[("x", "1")]);
    let store = FolderStore::new(root.path());
    let da = store.keep(a.path()).unwrap();
    let db = store.keep(b.path()).unwrap();
    assert_eq!(da, db);
    let images = std::fs::read_dir(root.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".img")
        })
        .count();
    assert_eq!(images, 1);
}

/// Writes `version` into the format version of the image's header, as an image written by an
/// older or a newer store would hold.
fn set_format(path: &std::path::Path, version: u32) {
    let mut bytes = std::fs::read(path).unwrap();
    bytes[8..12].copy_from_slice(&version.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn an_image_of_an_older_format_is_outdated_and_kept_again() {
    let root = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    folder_with(src.path(), &[("bin/rustc", "rustc")]);
    let store = FolderStore::new(root.path());
    let digest = store.keep(src.path()).unwrap();
    set_format(&store.image_path(&digest), carboy::VERSION - 1);
    assert_eq!(store.check(&digest), Err(StoreError::Outdated));
    assert_eq!(store.keep(src.path()), Ok(digest));
    assert_eq!(store.check(&digest), Ok(()), "keeping it again replaces it");
}

#[test]
fn an_image_of_a_newer_format_is_newer_and_left() {
    let root = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    folder_with(src.path(), &[("bin/rustc", "rustc")]);
    let store = FolderStore::new(root.path());
    let digest = store.keep(src.path()).unwrap();
    set_format(&store.image_path(&digest), carboy::VERSION + 1);
    assert_eq!(store.check(&digest), Err(StoreError::Newer));
    assert_eq!(store.keep(src.path()), Ok(digest));
    assert_eq!(
        store.check(&digest),
        Err(StoreError::Newer),
        "a newer store's image is left as it is"
    );
}

#[test]
fn a_digest_not_in_the_store_is_not_found() {
    let root = tempfile::tempdir().unwrap();
    let store = FolderStore::new(root.path());
    assert_eq!(store.check(&[7u8; 32]), Err(StoreError::NotFound));
}

#[test]
fn a_damaged_image_is_corrupt_not_found() {
    let root = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    folder_with(src.path(), &[("x", "1")]);
    let store = FolderStore::new(root.path());
    let digest = store.keep(src.path()).unwrap();
    std::fs::write(store.image_path(&digest), b"not an image").unwrap();
    assert_eq!(store.check(&digest), Err(StoreError::Corrupt));
}

/// Whether the file system of `dir` ignores case, found apart from the store: a file made under one
/// name and looked for under the same name in upper case.
fn ignores_case(dir: &std::path::Path) -> bool {
    std::fs::write(dir.join("probe-a"), b"").unwrap();
    let found = dir.join("PROBE-A").exists();
    std::fs::remove_file(dir.join("probe-a")).unwrap();
    found
}

/// ADR n5rb: a folder that takes two names differing in case for one file is refused, and one that
/// tells them apart is accepted; either way the folder is left empty. macOS's temporary folder
/// ignores case by default, Linux's does not, so each system checks the case it has.
#[test]
fn a_folder_is_checked_for_names_that_differ_in_case() {
    let dir = tempfile::tempdir().unwrap();
    let store = FolderStore::new(dir.path().join("store"));
    let scratch = dir.path().join("scratch");
    std::fs::create_dir(&scratch).unwrap();
    let got = store.check_folder(&scratch);
    if ignores_case(&scratch) {
        assert_eq!(got, Err(StoreError::FolderIgnoresCase));
    } else {
        assert_eq!(got, Ok(()));
    }
    assert_eq!(
        std::fs::read_dir(&scratch).unwrap().count(),
        0,
        "left empty"
    );
    assert!(store.check_folder(&dir.path().join("missing")).is_err());
}

#[test]
fn only_images_named_by_a_digest_are_listed_with_their_size() {
    let root = tempfile::tempdir().unwrap();
    let store = FolderStore::new(root.path().join("store"));
    assert_eq!(store.list(), Ok(vec![]), "a folder not made yet holds none");
    let src = tempfile::tempdir().unwrap();
    folder_with(src.path(), &[("bin/go", "go")]);
    let digest = store.keep(src.path()).unwrap();
    let dir = root.path().join("store");
    // A keep under way, a file of another name, and a folder named like an image.
    std::fs::write(dir.join(".keep-1.img"), b"partial").unwrap();
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();
    std::fs::write(dir.join(format!("{}.img", "A".repeat(64))), b"x").unwrap();
    std::fs::create_dir(dir.join(format!("{}.img", "b".repeat(64)))).unwrap();
    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].digest, digest);
    let size = std::fs::metadata(store.image_path(&digest)).unwrap().len();
    assert_eq!(listed[0].bytes, size);
    assert_eq!(store.remove(&digest), Ok(size));
    assert!(!store.image_path(&digest).exists());
    assert_eq!(store.list(), Ok(vec![]));
    assert_eq!(
        store.remove(&[0xbb; 32]),
        Err(StoreError::NotFound),
        "a folder named like an image is no pack to remove"
    );
}

/// A world that maps a pack keeps reading it after the pack is removed, until it unmaps it: the
/// removal takes the name, and the system frees the bytes once the last mapping goes. Windows
/// refuses to remove a mapped file instead, which this does not check.
#[cfg(unix)]
#[test]
fn a_mapped_pack_is_still_read_after_it_is_removed() {
    let root = tempfile::tempdir().unwrap();
    let store = FolderStore::new(root.path());
    let src = tempfile::tempdir().unwrap();
    folder_with(src.path(), &[("bin/node", "node")]);
    let digest = store.keep(src.path()).unwrap();
    let mapped = carboy_fs::MappedImage::open(&store.image_path(&digest)).unwrap();
    store.remove(&digest).unwrap();
    assert_eq!(mapped.image().digest(), digest);
    assert_eq!(store.check(&digest), Err(StoreError::NotFound));
}

#[test]
fn the_folder_store_passes_the_store_contract() {
    let root = tempfile::tempdir().unwrap();
    potion_testkit::store_contract(&FolderStore::new(root.path()));
}

/// Keeps `tree`, made in memory, as a pack of the store, as `keep` would keep a folder that holds
/// it, and gives its digest.
fn keep_tree(
    store: &FolderStore,
    root: &std::path::Path,
    tree: &carboy_testkit::FakeTree,
) -> potion::Digest {
    std::fs::create_dir_all(root).unwrap();
    let temp = root.join("made.img");
    let made = carboy_fs::snapshot(tree, &temp).expect("an image");
    std::fs::rename(&temp, store.image_path(&made.digest)).unwrap();
    made.digest
}

/// The entries of `dir`, named from it, for a test that says nothing was left.
fn entries(dir: &std::path::Path) -> Vec<String> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

/// ADR f4mr: a kept pack's tree comes back file for file, with every mode and symlink, so the
/// written folder has the pack's own digest; folders without write permission are filled.
#[cfg(unix)]
#[test]
fn a_kept_packs_tree_is_written_with_its_modes_and_symlinks_and_has_its_digest() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    folder_with(
        &src,
        &[
            ("bin/tool", "#!/bin/sh\n"),
            ("lib/libx.so", "x"),
            ("etc/secret", "s"),
            ("share/ro/doc.txt", "doc"),
            ("empty-file", ""),
        ],
    );
    std::fs::create_dir_all(src.join("var/empty")).unwrap();
    let mode = |path: &str, mode: u32| {
        std::fs::set_permissions(src.join(path), std::fs::Permissions::from_mode(mode)).unwrap()
    };
    mode("bin/tool", 0o755);
    mode("lib/libx.so", 0o444);
    mode("etc/secret", 0o600);
    mode("var/empty", 0o700);
    symlink("tool", src.join("bin/sh")).unwrap();
    symlink("/usr/lib/missing", src.join("lib/dangling")).unwrap();
    symlink("../share", src.join("bin/up")).unwrap();
    mode("share/ro", 0o555);

    let store = FolderStore::new(dir.path().join("store"));
    let digest = store.keep(&src).unwrap();
    let into = dir.path().join("out");
    store.write_tree(&digest, &into).expect("writes the tree");

    assert_eq!(
        potion_host::digest_of(&into).expect("a digest"),
        digest,
        "the written tree is the pack, by a digest worked out apart from the store"
    );
    let got = |path: &str| {
        std::fs::symlink_metadata(into.join(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    };
    assert_eq!(got("bin/tool"), 0o755);
    assert_eq!(got("lib/libx.so"), 0o444);
    assert_eq!(got("etc/secret"), 0o600);
    assert_eq!(got("share/ro"), 0o555);
    assert_eq!(
        std::fs::read_link(into.join("bin/sh")).unwrap(),
        std::path::Path::new("tool")
    );
    assert_eq!(
        std::fs::read_link(into.join("lib/dangling")).unwrap(),
        std::path::Path::new("/usr/lib/missing")
    );
    assert_eq!(
        entries(dir.path()),
        ["out", "src", "store"],
        "no partial folder is left"
    );
    std::fs::set_permissions(
        into.join("share/ro"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::set_permissions(src.join("share/ro"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// How the file system of `dir` takes two names that differ only as `a` and `b`, probed in a folder
/// of its own that is removed whole: `Some(true)` as one, `Some(false)` as two, `None` when it
/// cannot make a file named `a` at all (Wine in a container with no UTF-8 locale cannot make a name
/// that is not ASCII).
fn names_as_one(dir: &std::path::Path, a: &str, b: &str) -> Option<bool> {
    let probe = tempfile::tempdir_in(dir).unwrap();
    std::fs::write(probe.path().join(a), b"").ok()?;
    Some(probe.path().join(b).exists())
}

/// Whether the file system of `dir` takes two names as one when they differ only as `a` and `b`.
fn takes_as_one(dir: &std::path::Path, a: &str, b: &str) -> bool {
    names_as_one(dir, a, b).expect("a probe file")
}

/// ADR n5rb: a pack whose names differ only in case is written only into a folder that tells them
/// apart; into one that does not, it is refused before a file is written, and nothing is left.
/// macOS's temporary folder ignores case by default and Linux's does not, so each system checks
/// the case it has.
#[test]
fn a_pack_whose_names_differ_only_in_case_needs_a_folder_that_tells_them_apart() {
    let dir = tempfile::tempdir().unwrap();
    let store = FolderStore::new(dir.path().join("store"));
    let mut tree = carboy_testkit::FakeTree::new();
    tree.file(b"include/linux/xt_MARK.h", b"upper")
        .file(b"include/linux/xt_mark.h", b"lower");
    let digest = keep_tree(&store, &dir.path().join("store"), &tree);
    let into = dir.path().join("out");
    let got = store.write_tree(&digest, &into);
    if takes_as_one(dir.path(), "probe-a", "PROBE-A") {
        assert_eq!(got, Err(StoreError::FolderIgnoresCase));
        assert!(into.symlink_metadata().is_err(), "nothing is made");
    } else {
        assert_eq!(got, Ok(()));
        assert_eq!(
            std::fs::read(into.join("include/linux/xt_MARK.h")).unwrap(),
            b"upper"
        );
        assert_eq!(
            std::fs::read(into.join("include/linux/xt_mark.h")).unwrap(),
            b"lower"
        );
    }
    assert_eq!(
        entries(dir.path()),
        {
            let mut want = vec!["store".to_string()];
            if got.is_ok() {
                want.insert(0, "out".to_string());
            }
            want
        },
        "no partial folder is left"
    );
}

/// ADR f4mr: two names that the folder's file system takes as one, such as the same letter in two
/// Unicode normalisations on APFS, are `FolderCannotHold`, and nothing is left. A system that
/// keeps both writes both; one that cannot make such names fails, and leaves nothing either.
#[test]
fn names_the_folder_takes_as_one_are_refused_as_it_cannot_hold_the_pack() {
    let composed = "caf\u{e9}";
    let decomposed = "cafe\u{301}";
    let dir = tempfile::tempdir().unwrap();
    let store = FolderStore::new(dir.path().join("store"));
    let mut tree = carboy_testkit::FakeTree::new();
    tree.file(composed.as_bytes(), b"1")
        .file(decomposed.as_bytes(), b"2");
    let digest = keep_tree(&store, &dir.path().join("store"), &tree);
    let into = dir.path().join("out");
    let got = store.write_tree(&digest, &into);
    match names_as_one(dir.path(), composed, decomposed) {
        Some(false) => assert_eq!(got, Ok(())),
        as_one => {
            if as_one == Some(true) {
                assert!(
                    matches!(got, Err(StoreError::FolderCannotHold { .. })),
                    "{got:?}"
                );
            } else {
                assert!(got.is_err(), "{got:?}");
            }
            assert!(into.symlink_metadata().is_err(), "nothing is made");
            assert_eq!(entries(dir.path()), ["store"], "no partial folder is left");
        }
    }
}

/// A pack that holds a FIFO or a socket node is `FolderCannotHold`, since the store writes no node,
/// and nothing is left.
#[test]
fn a_pack_with_a_fifo_or_a_socket_node_cannot_be_written_and_nothing_is_left() {
    for kind in ["fifo", "socket"] {
        let dir = tempfile::tempdir().unwrap();
        let store = FolderStore::new(dir.path().join("store"));
        let mut tree = carboy_testkit::FakeTree::new();
        tree.file(b"bin/tool", b"x");
        match kind {
            "fifo" => tree.fifo(b"run/pipe"),
            _ => tree.socket(b"run/sock"),
        };
        let digest = keep_tree(&store, &dir.path().join("store"), &tree);
        let into = dir.path().join("out");
        let got = store.write_tree(&digest, &into);
        assert!(
            matches!(got, Err(StoreError::FolderCannotHold { .. })),
            "{kind}: {got:?}"
        );
        assert!(into.symlink_metadata().is_err(), "{kind}: nothing is made");
        assert_eq!(
            entries(dir.path()),
            ["store"],
            "{kind}: no partial folder is left"
        );
    }
}

#[test]
fn a_damaged_pack_is_corrupt_and_nothing_is_written() {
    let root = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    folder_with(src.path(), &[("x", "1")]);
    let store = FolderStore::new(root.path().join("store"));
    let digest = store.keep(src.path()).unwrap();
    std::fs::write(store.image_path(&digest), b"not an image").unwrap();
    let into = root.path().join("out");
    assert_eq!(store.write_tree(&digest, &into), Err(StoreError::Corrupt));
    assert!(into.symlink_metadata().is_err());
}

/// ADR f4mr: a pack whose image holds other bytes than its digest says, with every table whole, is
/// `Corrupt` when its tree is written, and nothing is left: the written tree is checked by its
/// digest, not only by its structure.
#[test]
fn a_pack_whose_bytes_differ_from_its_digest_is_corrupt_and_nothing_is_written() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("src");
    folder_with(&src, &[("bin/tool", "a unique line of the tool")]);
    let store = FolderStore::new(root.path().join("store"));
    let digest = store.keep(&src).unwrap();
    let image = store.image_path(&digest);
    let mut bytes = std::fs::read(&image).unwrap();
    let at = bytes
        .windows(6)
        .position(|w| w == b"unique")
        .expect("the file's bytes are in the image");
    bytes[at] = b'U';
    std::fs::write(&image, bytes).unwrap();
    assert_eq!(store.check(&digest), Ok(()), "the tables are whole");
    let into = root.path().join("out");
    assert_eq!(store.write_tree(&digest, &into), Err(StoreError::Corrupt));
    assert!(into.symlink_metadata().is_err(), "nothing is made");
    assert_eq!(
        entries(root.path()),
        ["src", "store"],
        "no partial folder is left"
    );
}

/// An installer that builds nothing, so a world that does not find the pack in the store fails
/// and never installs.
struct BuildsNothing;

impl potion::Installer for BuildsNothing {
    fn kind(&self) -> potion::Kind {
        potion::Kind::Userland
    }
    fn plan(&self, _: &str, _: &str) -> Result<potion::Plan, potion::PlanError> {
        Err(potion::PlanError::UnsupportedArch)
    }
}

/// Each file under `dir` with its length and the time it was last written.
fn files_with_times(dir: &std::path::Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let meta = e.metadata().unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                meta.len(),
                meta.modified().unwrap(),
            )
        })
        .collect();
    found.sort();
    found
}

/// ADR f4mr, decision 5: a thousand worlds that each ensure a kept pack and map its image find it in
/// the store; none plans an install, and the store and the scratch folder are as they were, so a
/// world adds no file and no byte for the pack.
#[test]
fn a_thousand_worlds_take_one_kept_pack_and_none_installs_or_writes() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("src");
    folder_with(
        &src,
        &[("usr/bin/sh", "a shell"), ("usr/bin/cc", "a compiler")],
    );
    let store = FolderStore::new(root.path().join("store"));
    let digest = store.keep(&src).unwrap();
    let pack = potion::LockedPack {
        kind: potion::Kind::Userland,
        version: "1.0.0".to_string(),
        arch: "aarch64".to_string(),
        digest,
    };
    let world = potion_testkit::FakeWorld::new(potion_testkit::Behaviour::Refuses);
    let scratch = root.path().join("scratch");
    std::fs::create_dir(&scratch).unwrap();
    let kept = files_with_times(&root.path().join("store"));
    let mut maps = Vec::new();
    for _ in 0..1000 {
        let found = potion::ensure(
            &pack,
            &potion::NoHost,
            &store,
            &BuildsNothing,
            &world,
            &scratch,
        );
        assert_eq!(found, Ok(potion::Ensured::Store));
        maps.push(carboy_fs::MappedImage::open(&store.image_path(&digest)).unwrap());
    }
    assert!(maps
        .iter()
        .all(|m| m.image().find(b"usr/bin/sh").unwrap().is_some()));
    assert!(world.plans().is_empty(), "no world planned an install");
    assert_eq!(files_with_times(&root.path().join("store")), kept);
    assert!(entries(&scratch).is_empty(), "no world wrote a file");
}

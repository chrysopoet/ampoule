//! Packs from potion, with potion's fake install world and its real store: what is installed,
//! locked, kept, refused and checked. No network and no VM.

use std::fs;
use std::path::Path;

use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::testkit as potion_testkit;
use poet_sandbox_packs::{lock_path, read_lock, PackRef, Packs};
use potion::{InstallError, Kind};
use potion_testkit::{Behaviour, FakeWorld};

fn files() -> Vec<(String, Vec<u8>)> {
    vec![
        ("bin/node".to_string(), b"#!/bin/sh\necho v26\n".to_vec()),
        ("lib/x.js".to_string(), b"js".to_vec()),
    ]
}

/// The packs under `dir/toolchains`, made in `dir/work`, so a test sees what is left in both.
fn packs_in(dir: &Path) -> Packs {
    Packs::new(dir.join("toolchains")).with_work_folder(dir.join("work"))
}

/// What is left in a folder, by name; none when it is not there.
fn left(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn node() -> PackRef {
    PackRef::parse("node@26.14.0").unwrap()
}

fn ensure(
    packs: &Packs,
    reference: &PackRef,
    lock: &Path,
    world: &FakeWorld,
) -> Result<poet_sandbox_packs::ReadyPack, poet_sandbox_packs::PackError> {
    packs.ensure(
        reference,
        Some(lock),
        Some(world),
        &poet_sandbox_image::CarboyWriter,
        &|_| {},
    )
}

#[test]
fn fresh_policy_pins_a_single_checked_pack_without_an_install_world() {
    let dir = tempfile::tempdir().unwrap();
    let packs = packs_in(dir.path());
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let first = ensure(&packs, &node(), &dir.path().join("first.lock"), &world).unwrap();
    let fresh = dir.path().join("other/policy.lock");
    let writer = poet_sandbox_image::CarboyWriter;
    assert!(packs.cached(&node(), Some(&fresh), &writer).unwrap());
    assert!(!fresh.exists(), "a cache probe cannot pin a pack");
    assert!(!packs.cached(&node(), Some(&fresh), &ChangedWriter).unwrap());
    assert!(!packs
        .cached(
            &PackRef::parse("node@26.15.0").unwrap(),
            Some(&fresh),
            &writer
        )
        .unwrap());
    let again = packs
        .ensure(&node(), Some(&fresh), None, &writer, &|_| {
            panic!("installed")
        })
        .unwrap();
    assert_eq!(first, again);
    assert_eq!(world.plans().len(), 1);
    assert_eq!(
        potion::hex(&read_lock(&fresh).unwrap().packs()[0].digest),
        first.digest
    );
}

#[test]
fn a_missing_pin_never_falls_through_to_another_digest() {
    let dir = tempfile::tempdir().unwrap();
    let packs = packs_in(dir.path());
    let first = ensure(
        &packs,
        &node(),
        &dir.path().join("one.lock"),
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    let lock = dir.path().join("two.lock");
    let other = Packs::new(dir.path().join("different"));
    let second = ensure(
        &other,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(vec![(
            "bin/node".into(),
            b"different".to_vec(),
        )])),
    )
    .unwrap();
    let writer = poet_sandbox_image::CarboyWriter;
    assert_ne!(first.digest, second.digest);
    assert!(packs
        .ensure(&node(), Some(&lock), None, &writer, &|_| {})
        .is_err());
    assert_eq!(
        potion::hex(&read_lock(&lock).unwrap().packs()[0].digest),
        second.digest
    );
    fs::rename(
        second.image.parent().unwrap(),
        packs.image(&second.digest).parent().unwrap(),
    )
    .unwrap();
    let fresh = dir.path().join("fresh.lock");
    assert!(!packs.cached(&node(), Some(&fresh), &writer).unwrap());
    for path in [Some(fresh.as_path()), None] {
        let error = packs
            .ensure(&node(), path, None, &writer, &|_| {})
            .unwrap_err();
        assert_eq!(error.code(), "toolchain_not_locked");
        assert!(error.to_string().contains("poet-sandbox toolchain lock"));
    }
    assert!(!fresh.exists());
    assert_eq!(
        packs
            .ensure(&node(), Some(&lock), None, &writer, &|_| {})
            .unwrap()
            .digest,
        second.digest
    );
}

#[test]
fn a_fresh_lock_requires_matching_metadata_and_intact_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let packs = packs_in(dir.path());
    let lock = dir.path().join("old.lock");
    let pack = ensure(
        &packs,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    let identity = pack.image.with_file_name("pack.lock");
    let record = fs::read_to_string(&identity).unwrap();
    let writer = poet_sandbox_image::CarboyWriter;
    let fresh = dir.path().join("new.lock");
    for bad in [
        record.replace(std::env::consts::ARCH, "other"),
        record.replace(&pack.digest, &"a".repeat(64)),
        record.replace("node", "go"),
    ] {
        fs::write(&identity, bad).unwrap();
        assert!(!packs.cached(&node(), Some(&fresh), &writer).unwrap());
    }
    fs::remove_file(&identity).unwrap();
    assert!(!packs.cached(&node(), Some(&fresh), &writer).unwrap());
    assert!(packs.cached(&node(), Some(&lock), &writer).unwrap());
    fs::write(&identity, record).unwrap();
    fs::write(&pack.image, b"damaged").unwrap();
    let error = packs
        .ensure(&node(), Some(&fresh), None, &writer, &|_| {})
        .unwrap_err();
    assert_eq!(error.code(), "toolchain_mismatch");
    assert!(!fresh.exists());
}

#[test]
fn an_unlocked_pack_is_installed_kept_as_an_image_and_locked() {
    let dir = tempfile::tempdir().unwrap();
    let packs = packs_in(dir.path());
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let ready = ensure(&packs, &node(), &lock, &world).unwrap();
    assert_eq!(world.plans().len(), 1, "installed once");
    assert!(ready.image.is_file());
    assert_eq!(ready.bins, ["bin"]);
    packs.check(&ready).unwrap();
    let locked = read_lock(&lock).unwrap();
    let row = locked
        .find(Kind::Node, std::env::consts::ARCH)
        .expect("the pack is locked");
    assert_eq!(row.version, "26.14.0");
    assert_eq!(potion::hex(&row.digest), ready.digest);
    let mount = ready.mount();
    assert_eq!(mount.guest_path(), "/toolchains/node");
    // Only the disk, stamp, identity and passing check are kept: no work folder, no
    // tree, no store.
    assert_eq!(
        left(&dir.path().join("toolchains")),
        std::slice::from_ref(&ready.digest)
    );
    // The record of a passing check needs an inode and a change time, which only Unix gives.
    let mut kept = vec![
        "pack.img",
        "pack.img.sha256",
        "pack.img.sidecar",
        "pack.lock",
    ];
    if cfg!(unix) {
        kept.insert(1, "pack.img.checked");
    }
    assert_eq!(
        left(&dir.path().join(format!("toolchains/{}", ready.digest))),
        kept
    );
    assert!(left(&dir.path().join("work")).is_empty());
}

#[test]
fn a_first_install_says_it_is_the_first_and_how_long_it_took_and_a_kept_pack_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let packs = packs_in(dir.path());
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let said = std::cell::RefCell::new(Vec::<String>::new());
    let run = |packs: &Packs| {
        packs
            .ensure(
                &node(),
                Some(&lock),
                Some(&world),
                &poet_sandbox_image::CarboyWriter,
                &|line| said.borrow_mut().push(line.to_string()),
            )
            .unwrap()
    };
    run(&packs);
    let first = said.borrow().clone();
    assert_eq!(first.len(), 3, "{first:?}");
    assert!(
        first[0].starts_with("installing node@26.14.0 "),
        "{first:?}"
    );
    assert!(first[0].contains("first run"), "{first:?}");
    assert!(
        first[1].starts_with("installed node@26.14.0 in "),
        "{first:?}"
    );
    assert!(first[1].ends_with(" s"), "{first:?}");
    assert!(first[2].starts_with("writing the disk image"), "{first:?}");
    said.borrow_mut().clear();
    run(&packs);
    assert!(said.borrow().is_empty(), "{:?}", said.borrow());
}

#[test]
fn a_locked_and_kept_pack_installs_nothing_again() {
    let dir = tempfile::tempdir().unwrap();
    let packs = Packs::new(dir.path().join("toolchains"));
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    let first = ensure(
        &packs,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    let world = FakeWorld::new(Behaviour::Unavailable);
    let again = ensure(&packs, &node(), &lock, &world).unwrap();
    assert!(world.plans().is_empty(), "nothing installed");
    assert_eq!(again, first);
    // Without any world, a kept pack is still ready.
    let none = packs
        .ensure(
            &node(),
            Some(&lock),
            None,
            &poet_sandbox_image::CarboyWriter,
            &|_| {},
        )
        .unwrap();
    assert_eq!(none, first);
}

/// The carboy writer under another producer, as a changed writer, format or layout would be.
struct ChangedWriter;

impl poet_sandbox::DiskWriter for ChangedWriter {
    fn write(
        &self,
        source: &Path,
        image: &Path,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<poet_sandbox::DiskImage, poet_sandbox::Error> {
        poet_sandbox_image::CarboyWriter.write(source, image, cancel)
    }

    fn producer(&self) -> String {
        "a changed writer".to_string()
    }
}

#[test]
fn a_kept_pack_another_producer_wrote_is_built_again() {
    let dir = tempfile::tempdir().unwrap();
    let packs = Packs::new(dir.path().join("toolchains"));
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    ensure(
        &packs,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    let changed = |world: &FakeWorld| {
        packs
            .ensure(&node(), Some(&lock), Some(world), &ChangedWriter, &|_| {})
            .unwrap()
    };
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let again = changed(&world);
    assert_eq!(world.plans().len(), 1, "built again by the changed writer");
    packs.check(&again).unwrap();
    // Kept now with the changed writer's name, it is not built again by that writer.
    let world = FakeWorld::new(Behaviour::Unavailable);
    assert_eq!(changed(&world), again);
    assert!(world.plans().is_empty(), "nothing installed");
}

#[test]
fn a_locked_pack_that_installs_with_another_digest_is_a_mismatch_and_nothing_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let toolchains = dir.path().join("toolchains");
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    ensure(
        &Packs::new(dir.path().join("elsewhere")),
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    // The same version installs other bytes on this machine: the lock is not met.
    let other = vec![("bin/node".to_string(), b"changed".to_vec())];
    let error = ensure(
        &packs_in(dir.path()),
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(other)),
    )
    .unwrap_err();
    assert_eq!(error.code(), "toolchain_mismatch");
    assert!(left(&toolchains).is_empty());
    assert!(left(&dir.path().join("work")).is_empty());
}

#[test]
fn a_failed_install_keeps_its_cause_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let toolchains = dir.path().join("toolchains");
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    for (behaviour, cause) in [
        (Behaviour::Refuses, "refused"),
        (Behaviour::ExitsWith(3), "failed"),
        (Behaviour::Unavailable, "unavailable"),
    ] {
        let error = ensure(
            &packs_in(dir.path()),
            &node(),
            &lock,
            &FakeWorld::new(behaviour),
        )
        .unwrap_err();
        assert_eq!(error.code(), "toolchain_install_failed", "{cause}");
        let poet_sandbox_packs::PackError::InstallFailed { cause: got, .. } = &error else {
            panic!("{error:?}");
        };
        let name = match got {
            InstallError::Refused => "refused",
            InstallError::TimedOut => "timed_out",
            InstallError::Failed { .. } => "failed",
            InstallError::Unavailable { .. } => "unavailable",
        };
        assert_eq!(name, cause);
        assert!(!lock.exists(), "a failed install locks nothing");
        assert!(left(&toolchains).is_empty(), "{cause}");
        assert!(left(&dir.path().join("work")).is_empty(), "{cause}");
    }
}

#[test]
fn a_pack_that_is_not_kept_without_a_world_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let error = Packs::new(dir.path().join("toolchains"))
        .ensure(
            &node(),
            None,
            None,
            &poet_sandbox_image::CarboyWriter,
            &|_| {},
        )
        .unwrap_err();
    assert_eq!(error.code(), "toolchain_no_install_world");
    assert!(error.to_string().contains("not kept"));
}

#[test]
fn a_changed_image_fails_its_check_and_is_left_to_look_at() {
    let dir = tempfile::tempdir().unwrap();
    let packs = Packs::new(dir.path().join("toolchains"));
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    let ready = ensure(
        &packs,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    let mut bytes = fs::read(&ready.image).unwrap();
    bytes[0] ^= 1;
    fs::write(&ready.image, bytes).unwrap();
    let error = packs
        .check_in_background(std::slice::from_ref(&ready))
        .wait()
        .unwrap_err();
    assert_eq!(error.code(), "toolchain_mismatch");
    assert!(ready.image.is_file());
}

/// A pack that passed its check is not read again while its files are unchanged, and an image
/// changed after that, in place and at the same size, fails its next check. Unix only: another
/// system gives no inode and change time, so there every check reads the files.
#[test]
#[cfg(unix)]
fn a_checked_pack_is_read_again_only_once_changed() {
    let dir = tempfile::tempdir().unwrap();
    let packs = Packs::new(dir.path().join("toolchains"));
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    let ready = ensure(
        &packs,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    packs.check(&ready).unwrap();
    let mut checked = ready.image.as_os_str().to_owned();
    checked.push(".checked");
    assert!(
        std::path::Path::new(&checked).is_file(),
        "the passing check is recorded"
    );
    packs.check(&ready).unwrap();
    let mut bytes = fs::read(&ready.image).unwrap();
    bytes[0] ^= 1;
    std::thread::sleep(std::time::Duration::from_millis(10));
    fs::OpenOptions::new()
        .write(true)
        .open(&ready.image)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
        .unwrap();
    let error = packs.check(&ready).unwrap_err();
    assert_eq!(error.code(), "toolchain_mismatch");
    assert!(
        !std::path::Path::new(&checked).exists(),
        "a failed check is not recorded"
    );
}

#[test]
fn a_changed_sidecar_fails_its_check_and_a_missing_one_is_built_again() {
    let dir = tempfile::tempdir().unwrap();
    let packs = Packs::new(dir.path().join("toolchains"));
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    let ready = ensure(
        &packs,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    let sidecar = poet_sandbox::sidecar_path(&ready.image);
    let mut bytes = fs::read(&sidecar).unwrap();
    bytes[2000] ^= 1;
    fs::write(&sidecar, bytes).unwrap();
    let error = packs.check(&ready).unwrap_err();
    assert_eq!(error.code(), "toolchain_mismatch");
    // A pack whose sidecar is gone is not kept: it is installed again.
    fs::remove_file(&sidecar).unwrap();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let again = ensure(&packs, &node(), &lock, &world).unwrap();
    assert_eq!(world.plans().len(), 1, "installed again");
    packs.check(&again).unwrap();
}

#[test]
fn a_newer_version_than_the_lock_names_is_installed_and_replaces_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let packs = Packs::new(dir.path().join("toolchains"));
    let lock = lock_path(&dir.path().join("poet-sandbox.toml"));
    ensure(
        &packs,
        &node(),
        &lock,
        &FakeWorld::new(Behaviour::Writes(files())),
    )
    .unwrap();
    let newer = PackRef::parse("node@26.15.0").unwrap();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    ensure(&packs, &newer, &lock, &world).unwrap();
    assert_eq!(world.plans().len(), 1);
    let locked = read_lock(&lock).unwrap();
    assert_eq!(locked.packs().len(), 1);
    assert_eq!(locked.packs()[0].version, "26.15.0");
}

/// The install world makes the folder it installs into a workspace, and a workspace is never inside
/// the products' data folder, where the packs are kept. So a pack is installed in a work folder
/// outside the packs' folder: by default the system's temporary folder.
#[test]
fn a_pack_is_installed_outside_the_folder_of_the_packs() {
    struct Where(std::cell::RefCell<Vec<std::path::PathBuf>>, FakeWorld);
    impl potion::InstallWorld for Where {
        fn install(&self, plan: &potion::Plan, into: &Path) -> Result<(), InstallError> {
            self.0.borrow_mut().push(into.to_path_buf());
            self.1.install(plan, into)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let toolchains = dir.path().join("data/toolchains");
    let world = Where(
        std::cell::RefCell::default(),
        FakeWorld::new(Behaviour::Writes(files())),
    );
    Packs::new(&toolchains)
        .ensure(
            &node(),
            None,
            Some(&world),
            &poet_sandbox_image::CarboyWriter,
            &|_| {},
        )
        .unwrap();
    let into = world.0.borrow()[0].clone();
    assert!(
        !into.starts_with(dir.path().join("data")),
        "{}",
        into.display()
    );
    assert!(into.starts_with(std::env::temp_dir()), "{}", into.display());
    assert!(!into.exists(), "the work folder is removed");
}

//! The pack flow with fakes: each failure of the world or the store reaches the caller as its
//! constant identity, and a pack's digest is the store's (ADR f4mr, decisions 1 to 7).

use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::testkit as potion_testkit;
use potion::{
    install_pack, InstallError, Installer, Kind, PackError, PlanError, Store, StoreError,
    MAX_STDERR_BYTES,
};
use potion_testkit::{Behaviour, FakeStore, FakeWorld};
use proptest::prelude::*;

/// An installer whose plan is fixed, so the core is tested without any kind's adapter.
struct FixedInstaller;

impl Installer for FixedInstaller {
    fn kind(&self) -> Kind {
        Kind::Rust
    }
    fn plan(&self, version: &str, arch: &str) -> Result<potion::Plan, PlanError> {
        if version != "1.100.1" {
            return Err(PlanError::BadVersion);
        }
        Ok(potion::Plan {
            kind: Kind::Rust,
            version: version.to_string(),
            arch: arch.to_string(),
            program: vec!["fixed".to_string()],
            hosts: vec!["static.rust-lang.org".to_string()],
        })
    }
}

fn files() -> Vec<(String, Vec<u8>)> {
    vec![
        ("bin/rustc".to_string(), b"rustc".to_vec()),
        ("lib/std.rlib".to_string(), b"std".to_vec()),
    ]
}

#[test]
fn a_pack_is_kept_under_the_digest_of_what_the_world_wrote() {
    let scratch = tempfile::tempdir().unwrap();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let store = FakeStore::new();
    let pack = install_pack(
        &FixedInstaller,
        &world,
        &store,
        "1.100.1",
        "aarch64",
        scratch.path(),
    )
    .expect("installs");
    assert_eq!(pack.plan.kind, Kind::Rust);
    assert_eq!(world.plans(), vec![pack.plan.clone()]);
    assert_eq!(store.len(), 1);
    assert!(store.check(&pack.digest).is_ok());
}

#[test]
fn the_same_folder_gives_the_same_digest_and_one_pack() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let store = FakeStore::new();
    let a = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::Writes(files())),
        &store,
        "1.100.1",
        "aarch64",
        first.path(),
    )
    .unwrap();
    let b = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::Writes(files())),
        &store,
        "1.100.1",
        "aarch64",
        second.path(),
    )
    .unwrap();
    assert_eq!(a.digest, b.digest);
    assert_eq!(store.len(), 1);
}

#[test]
fn a_bad_version_is_refused_before_anything_runs() {
    let scratch = tempfile::tempdir().unwrap();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let err = install_pack(
        &FixedInstaller,
        &world,
        &FakeStore::new(),
        "stable",
        "aarch64",
        scratch.path(),
    )
    .unwrap_err();
    assert_eq!(err, PackError::Plan(PlanError::BadVersion));
    assert!(world.plans().is_empty());
}

#[test]
fn each_failure_of_the_world_keeps_its_identity() {
    let cases = [
        (Behaviour::Refuses, InstallError::Refused),
        (Behaviour::Hangs, InstallError::TimedOut),
        (
            Behaviour::ExitsWith(3),
            InstallError::failed(3, b"the fake program exited with 3\n"),
        ),
        (
            Behaviour::CutOff(files()),
            InstallError::failed(1, b"the connection was cut off\n"),
        ),
    ];
    for (behaviour, expected) in cases {
        let scratch = tempfile::tempdir().unwrap();
        let store = FakeStore::new();
        let err = install_pack(
            &FixedInstaller,
            &FakeWorld::new(behaviour),
            &store,
            "1.100.1",
            "aarch64",
            scratch.path(),
        )
        .unwrap_err();
        assert_eq!(err, PackError::Install(expected));
        assert!(store.is_empty(), "a failed install keeps no pack");
    }
}

#[test]
fn a_world_that_cannot_run_says_so_with_its_detail() {
    let scratch = tempfile::tempdir().unwrap();
    let err = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::Unavailable),
        &FakeStore::new(),
        "1.100.1",
        "aarch64",
        scratch.path(),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        PackError::Install(InstallError::Unavailable { .. })
    ));
}

#[test]
fn a_full_disk_while_the_pack_is_kept_is_disk_full() {
    let scratch = tempfile::tempdir().unwrap();
    let store = FakeStore::failing(StoreError::DiskFull);
    let err = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::Writes(files())),
        &store,
        "1.100.1",
        "aarch64",
        scratch.path(),
    )
    .unwrap_err();
    assert_eq!(err, PackError::Store(StoreError::DiskFull));
}

/// An installer whose packs hold names that differ only in case (ADR n5rb).
struct CaseInstaller;

impl Installer for CaseInstaller {
    fn kind(&self) -> Kind {
        Kind::Userland
    }
    fn plan(&self, version: &str, arch: &str) -> Result<potion::Plan, PlanError> {
        FixedInstaller.plan(version, arch)
    }
    fn needs_case(&self) -> bool {
        true
    }
}

/// ADR n5rb: for an installer whose packs need it, a folder that ignores case is refused before the
/// world runs anything into it, so no pack that lost files is kept; for one whose packs do not, the
/// folder is not checked.
#[test]
fn a_folder_that_ignores_case_is_refused_before_the_world_runs() {
    let scratch = tempfile::tempdir().unwrap();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let store = FakeStore::folder_failing(StoreError::FolderIgnoresCase);
    let err = install_pack(
        &CaseInstaller,
        &world,
        &store,
        "1.100.1",
        "aarch64",
        scratch.path(),
    )
    .unwrap_err();
    assert_eq!(err, PackError::Store(StoreError::FolderIgnoresCase));
    assert!(world.plans().is_empty(), "the world ran nothing");
    assert!(store.is_empty(), "nothing was kept");
    assert!(!FixedInstaller.needs_case());
    let pack = install_pack(
        &FixedInstaller,
        &world,
        &store,
        "1.100.1",
        "aarch64",
        scratch.path(),
    );
    assert!(pack.is_ok(), "a pack with no such names is not checked");
}

/// ADR f4mr decision 7: a world that cannot run keeps no pack, and the next install of the same
/// version, on the same store, gives the digest a clean install gives. No retry happens in the
/// library; the caller calls again.
#[test]
fn a_failed_install_keeps_nothing_and_the_next_one_gives_the_same_digest() {
    let clean_store = FakeStore::new();
    let clean = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::Writes(files())),
        &clean_store,
        "1.100.1",
        "aarch64",
        tempfile::tempdir().unwrap().path(),
    )
    .unwrap();

    let store = FakeStore::new();
    let failed = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::Unavailable),
        &store,
        "1.100.1",
        "aarch64",
        tempfile::tempdir().unwrap().path(),
    );
    assert!(
        matches!(
            failed,
            Err(PackError::Install(InstallError::Unavailable { .. }))
        ),
        "{failed:?}"
    );
    assert!(store.is_empty(), "a failed install keeps no pack");

    let again = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::Writes(files())),
        &store,
        "1.100.1",
        "aarch64",
        tempfile::tempdir().unwrap().path(),
    )
    .unwrap();
    assert_eq!(again.digest, clean.digest);
}

/// ADR f4mr: a failed install carries the program's standard error as data, so a caller logs why
/// it stopped and still decides on the identity alone.
#[test]
fn a_failed_install_carries_the_programs_standard_error() {
    let scratch = tempfile::tempdir().unwrap();
    let err = install_pack(
        &FixedInstaller,
        &FakeWorld::new(Behaviour::ExitsWith(7)),
        &FakeStore::new(),
        "1.100.1",
        "aarch64",
        scratch.path(),
    )
    .unwrap_err();
    match err {
        PackError::Install(InstallError::Failed { exit, stderr }) => {
            assert_eq!(exit, 7);
            assert_eq!(stderr, "the fake program exited with 7\n");
        }
        other => panic!("{other:?}"),
    }
}

fn kept(stderr: &[u8]) -> String {
    match InstallError::failed(1, stderr) {
        InstallError::Failed { stderr, .. } => stderr,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_short_message_is_kept_whole_and_a_long_one_by_its_end() {
    assert_eq!(kept(b"wget: bad address\n"), "wget: bad address\n");
    assert_eq!(kept(b""), "");
    let mut long = vec![b'a'; MAX_STDERR_BYTES];
    long.extend_from_slice(b"the last line\n");
    let got = kept(&long);
    assert_eq!(got.len(), MAX_STDERR_BYTES);
    assert!(got.ends_with("the last line\n"));
}

#[test]
fn a_character_cut_at_the_start_is_dropped_not_replaced() {
    let mut long = "\u{e9}".repeat(MAX_STDERR_BYTES / 2 + 1).into_bytes();
    long.insert(0, b'x');
    let got = kept(&long);
    assert!(!got.contains('\u{fffd}'), "no replacement character");
    assert!(got.chars().all(|c| c == '\u{e9}'));
}

proptest! {
    #[test]
    fn any_bytes_give_at_most_the_bound_and_keep_the_last_line(
        bytes in proptest::collection::vec(any::<u8>(), 0..3 * MAX_STDERR_BYTES),
    ) {
        let mut stderr = bytes.clone();
        stderr.extend_from_slice(b"\nthe end\n");
        let got = kept(&stderr);
        // Each byte that is not UTF-8 becomes one replacement character of three bytes.
        prop_assert!(got.chars().count() <= MAX_STDERR_BYTES);
        prop_assert!(got.ends_with("\nthe end\n"));
    }
}

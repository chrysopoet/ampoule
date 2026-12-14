//! potion's install world on the real VM sandbox. Opt-in: they need the VM (macOS with
//! libkrun and the runner built beside the command), so they are ignored by default; run them with
//! `cargo test -p ampoule-install -- --ignored`. None needs the network: a host the policy does
//! not allow is refused, which is the case under test.

#![cfg(unix)]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ampoule_install::VmInstallWorld;
use potion::{InstallError, InstallWorld, Plan};

/// Whether `dir` is in a workspace of this user's, as workroom finds it.
fn in_a_workspace(dir: &std::path::Path) -> bool {
    let locations = ampoule_data::Locations::here().expect("this user's locations");
    match locations.workspace_of(&std::fs::canonicalize(dir).unwrap()) {
        Ok(_) => true,
        Err(ampoule_data::DataError::NoWorkspace { .. }) => false,
        Err(other) => panic!("{other}"),
    }
}

fn world(timeout: Duration) -> VmInstallWorld {
    let runner =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/release/ampoule-krun-runner");
    let secrets = ampoule_vm::Secrets::here().expect("the secret store is here");
    let vm = ampoule_vm::Vm::new(secrets, runner, Arc::new(AtomicBool::new(false)));
    VmInstallWorld::new(vm, timeout)
}

fn plan(program: &[&str], hosts: &[&str]) -> Plan {
    Plan {
        kind: potion::Kind::Rust,
        version: "1.100.1".to_string(),
        arch: std::env::consts::ARCH.to_string(),
        program: program.iter().map(|s| s.to_string()).collect(),
        hosts: hosts.iter().map(|s| s.to_string()).collect(),
    }
}

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary folder")
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_program_that_writes_a_file_gives_it_back_to_the_folder() {
    let dir = folder();
    world(Duration::from_secs(120))
        .install(
            &plan(&["sh", "-c", "echo hello > out.txt"], &[]),
            dir.path(),
        )
        .expect("installs");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.txt")).unwrap(),
        "hello\n"
    );
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_host_the_plan_does_not_allow_is_refused() {
    let dir = folder();
    let err = world(Duration::from_secs(120))
        .install(
            &plan(
                &["sh", "-c", "wget -q -O /dev/null https://example.com"],
                &["static.rust-lang.org"],
            ),
            dir.path(),
        )
        .unwrap_err();
    assert_eq!(err, InstallError::Refused);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "a refused install gives back nothing"
    );
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_program_past_its_time_limit_is_timed_out() {
    let dir = folder();
    let err = world(Duration::from_secs(3))
        .install(&plan(&["sleep", "30"], &[]), dir.path())
        .unwrap_err();
    assert_eq!(err, InstallError::TimedOut);
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_failing_program_gives_its_exit_code_and_applies_nothing() {
    let dir = folder();
    let err = world(Duration::from_secs(120))
        .install(
            &plan(&["sh", "-c", "echo partial > half.txt; exit 3"], &[]),
            dir.path(),
        )
        .unwrap_err();
    assert_eq!(err, InstallError::Failed { exit: 3 });
    assert!(
        !dir.path().join("half.txt").exists(),
        "a failed install applies nothing"
    );
}

#[test]
fn a_plan_for_another_architecture_is_unavailable_and_nothing_runs() {
    let dir = folder();
    let mut other = plan(&["true"], &[]);
    other.arch = "riscv64".to_string();
    let err = world(Duration::from_secs(5))
        .install(&other, dir.path())
        .unwrap_err();
    assert!(matches!(err, InstallError::Unavailable { .. }));
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn an_install_leaves_no_workspace_behind_whether_it_passes_or_fails() {
    let world = world(Duration::from_secs(120));
    let passed = folder();
    world
        .install(
            &plan(&["sh", "-c", "echo hi > out.txt"], &[]),
            passed.path(),
        )
        .expect("installs");
    assert!(
        !in_a_workspace(passed.path()),
        "a passed install left its workspace"
    );
    let failed = folder();
    let err = world
        .install(&plan(&["sh", "-c", "exit 3"], &[]), failed.path())
        .unwrap_err();
    assert_eq!(err, InstallError::Failed { exit: 3 });
    assert!(
        !in_a_workspace(failed.path()),
        "a failed install left its workspace"
    );
}

/// An install that cannot start, on a home of the test's own with no runner: the workspace it made
/// for its folder is gone all the same. No VM and no network: the guest image's folder is made
/// empty, so nothing is fetched, and the missing runner stops the run before a boot.
#[test]
fn an_install_that_cannot_start_leaves_no_workspace_behind() {
    let dir = folder();
    let home = std::fs::canonicalize(dir.path()).unwrap().join("home");
    let into = home.with_file_name("into");
    std::fs::create_dir_all(&into).unwrap();
    let locations = ampoule_data::Locations::at(home.clone(), home.clone());
    let digest = ampoule_policy::base_image_digest(std::env::consts::ARCH)
        .expect("an image is pinned for this machine");
    std::fs::create_dir_all(locations.image_dir(&digest).unwrap()).unwrap();
    let store = std::sync::Arc::new(ampoule_testkit::FakeSecretStore::default());
    let secrets = ampoule_vm::Secrets::new(locations, store);
    let vm = ampoule_vm::Vm::new(
        secrets,
        home.join("no-runner"),
        Arc::new(AtomicBool::new(false)),
    );
    let err = VmInstallWorld::new(vm, Duration::from_secs(5))
        .install(&plan(&["true"], &[]), &into)
        .unwrap_err();
    assert!(matches!(err, InstallError::Unavailable { .. }), "{err:?}");
    let locations = ampoule_data::Locations::at(home.clone(), home);
    assert!(matches!(
        locations.workspace_of(&into),
        Err(ampoule_data::DataError::NoWorkspace { .. })
    ));
}

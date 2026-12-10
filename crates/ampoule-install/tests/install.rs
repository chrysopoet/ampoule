//! potion's install world on the real VM sandbox (ADR 0075). Opt-in: they need the VM (macOS with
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

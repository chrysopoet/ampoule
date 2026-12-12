//! What a machine says when it cannot boot a guest: no runner, no libkrun. Neither needs a hypervisor.
#![cfg(unix)]

use ampoule_krun::KrunMachine;
use ampoule_sandbox::{ErrorCode, Machine, World};
use sequester_process::System;

fn world() -> World {
    World {
        image: std::env::temp_dir(),
        image_digest: "0000000000000000000000000000000000000000000000000000000000000000".into(),
        grants: vec![],
        memory_mib: 256,
        cpus: 1,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
        disks: vec![],
    }
}

fn code(machine: &KrunMachine) -> ErrorCode {
    match machine.boot(&world()) {
        Err(error) => error.code(),
        Ok(_) => panic!("booted"),
    }
}

#[test]
fn a_runner_that_is_not_there_is_unavailable() {
    let machine = KrunMachine::new(Box::<System>::default(), "/nonexistent/ampoule-krun-runner");
    assert_eq!(code(&machine), ErrorCode::SandboxUnavailable);
}

#[test]
fn a_machine_without_libkrun_is_unavailable_and_says_so_quickly() {
    // Set before any thread starts the runner; this file has no other test that reads it.
    std::env::set_var("AMPOULE_LIBKRUN", "/nonexistent/libkrun.dylib");
    let machine = KrunMachine::new(
        Box::<System>::default(),
        env!("CARGO_BIN_EXE_ampoule-krun-runner"),
    );
    let started = std::time::Instant::now();
    match machine.boot(&world()) {
        Err(error) => {
            assert_eq!(error.code(), ErrorCode::SandboxUnavailable);
            assert!(error.to_string().contains("libkrun"), "{error}");
        }
        Ok(_) => panic!("booted"),
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "waited for the boot timeout"
    );
}

#[test]
fn a_world_that_is_not_valid_is_refused_before_anything_starts() {
    let machine = KrunMachine::new(Box::<System>::default(), "/nonexistent/ampoule-krun-runner");
    let mut bad = world();
    bad.image = "/nonexistent/image".into();
    match ampoule_sandbox::boot_checked(&machine, &bad, "any") {
        Err(error) => assert_eq!(error.code(), ErrorCode::PolicyInvalid),
        Ok(_) => panic!("booted"),
    }
}

/// A runner that is a script: it prints `said` on standard error and exits with `code`.
///
/// `cp`, another process, writes the script, so this process never has it open for writing. The
/// tests here run in parallel, and a child that another test starts holds a copy of every file
/// this process has open until it execs. A script written here could still be open in such a child
/// when it is started, and Linux then refuses to run it (`ETXTBSY`, "Text file busy").
fn fake_runner(folder: &std::path::Path, said: &str, code: i32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let text = folder.join("runner.txt");
    std::fs::write(
        &text,
        format!("#!/bin/sh\necho '{said}' >&2\nexit {code}\n"),
    )
    .unwrap();
    let path = folder.join("runner");
    let copied = std::process::Command::new("cp")
        .arg(&text)
        .arg(&path)
        .status()
        .unwrap();
    assert!(copied.success(), "cp ended with {copied}");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn boot_error(said: &str, code: i32) -> ampoule_sandbox::Error {
    let folder = tempfile::tempdir().unwrap();
    let machine = KrunMachine::new(
        Box::<System>::default(),
        fake_runner(folder.path(), said, code),
    );
    match machine.boot(&world()) {
        Err(error) => error,
        Ok(_) => panic!("booted"),
    }
}

#[test]
fn a_runner_that_refuses_its_command_line_is_named_with_its_exit_code() {
    let error = boot_error("unknown argument --overlay", 2);
    assert_eq!(error.code(), ErrorCode::RunnerRefused);
    match error {
        ampoule_sandbox::Error::RunnerRefused { code, output } => {
            assert_eq!(code, 2);
            assert!(
                output.contains("--overlay"),
                "the runner's words are kept: {output}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_runner_with_another_protocol_is_a_mismatch_with_both_numbers() {
    match boot_error("7", 5) {
        ampoule_sandbox::Error::RunnerMismatch { sent, found } => {
            assert_eq!(sent, ampoule_krun::runner::PROTOCOL);
            assert_eq!(found, 7);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_protocol_exit_that_states_no_number_stays_a_lost_guest() {
    assert_eq!(boot_error("something else", 5).code(), ErrorCode::GuestLost);
}

#[test]
fn another_exit_of_the_runner_is_a_lost_guest_that_prints_a_plain_code() {
    let error = boot_error("boom", 9);
    assert_eq!(error.code(), ErrorCode::GuestLost);
    let text = error.to_string();
    assert!(text.contains("exit 9") && !text.contains("Some("), "{text}");
}

#[test]
fn the_real_runner_refuses_another_protocol_before_it_reads_the_rest() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ampoule-krun-runner"))
        .args(["--protocol", "99", "--a-flag-of-a-newer-host"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(ampoule_krun::runner::EXIT_PROTOCOL));
    assert_eq!(
        ampoule_krun::runner::protocol_of_runner(&out.stderr),
        Some(ampoule_krun::runner::PROTOCOL)
    );
}

#[test]
fn the_real_runner_without_a_protocol_refuses_with_the_usage_code() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ampoule-krun-runner"))
        .args(["--image", "/i"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(ampoule_krun::runner::EXIT_USAGE));
    // Its words tell a reader that the host is the older one (the wording is the thing under test).
    assert!(String::from_utf8_lossy(&out.stderr).contains("host that started this runner is older"));
}

#[test]
fn the_real_runner_prints_its_help_on_standard_output() {
    for flag in ["--help", "-h"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ampoule-krun-runner"))
            .arg(flag)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            ampoule_krun::runner::help()
        );
        assert!(out.stderr.is_empty());
    }
}

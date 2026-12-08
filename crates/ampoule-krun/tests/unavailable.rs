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

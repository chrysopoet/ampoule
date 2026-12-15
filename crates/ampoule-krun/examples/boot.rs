//! Measures one guest's life on this machine, for ledgerbook: boots a clone of the image
//! until its agent answers, runs the start checks, runs `true`, and stops it. Prints one run in the
//! form `ledgerbook record` reads, with each phase in milliseconds.
//!
//! ```sh
//! cargo build --release -p ampoule-krun --examples
//! codesign -s - -f --entitlements crates/ampoule-krun/hypervisor.entitlements target/release/ampoule-krun-runner
//! ledgerbook run -- target/release/examples/boot target/release/ampoule-krun-runner IMAGE_FOLDER
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use ampoule_clone::DiskCloner;
use ampoule_krun::KrunMachine;
use ampoule_sandbox::{Cloner, GuestCommand, GuestExit, Machine, World};
use sequester_process::System;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [runner, image] = args.as_slice() else {
        eprintln!("boot: usage: boot RUNNER IMAGE_FOLDER");
        return ExitCode::from(2);
    };
    match measure(PathBuf::from(runner), PathBuf::from(image)) {
        Ok(run) => {
            println!("{run}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("boot: {error}");
            ExitCode::from(1)
        }
    }
}

fn measure(runner: PathBuf, image: PathBuf) -> Result<String, Box<dyn std::error::Error>> {
    let copies = tempfile::tempdir()?;
    // The guest boots a clone, as a run does, so the image is never written.
    let root = DiskCloner::new(copies.path()).clone_workspace(&image)?;
    let machine = KrunMachine::new(Box::<System>::default(), runner);
    let world = World {
        root_image: None,
        image: root.root().to_path_buf(),
        image_digest: "0".repeat(64),
        grants: vec![],
        memory_mib: 512,
        cpus: 2,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
        disks: vec![],
    };
    let started = Instant::now();
    let mut guest = machine.boot(&world)?;
    let booted = Instant::now();
    guest.check()?;
    let checked = Instant::now();
    let outcome = guest.exec(&GuestCommand::new(["true"]))?;
    let ran = Instant::now();
    guest.stop()?;
    let stopped = Instant::now();
    if outcome.exit != GuestExit::Code(0) {
        return Err(format!("true ended with {:?}", outcome.exit).into());
    }
    root.delete()?;
    let ms = |from: Instant, to: Instant| (to - from).as_secs_f64() * 1000.0;
    let number = |name: &str, value: f64| {
        format!(
            r#"{{"name":"{name}","kind":"number","value":{value:.3},"unit":"ms","better":"lower"}}"#
        )
    };
    Ok(format!(
        r#"{{"measurement":"sandbox-boot","observations":[{},{},{},{}]}}"#,
        number("boot", ms(started, booted)),
        number("check", ms(booted, checked)),
        number("exec", ms(checked, ran)),
        number("stop", ms(ran, stopped)),
    ))
}

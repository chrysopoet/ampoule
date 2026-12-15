//! Measures a read-only grant given as a disk, for ledgerbook: writes the folder as a disk on the
//! host, boots a clone of the image with the disk, and reads every file of it in the guest, cold.
//! Prints one JSON object with the write, the boot and the read in milliseconds, the bytes on the
//! host and the bytes the guest read.
//!
//! Cells: `disk` (the folder written by `ampoule-carboy`, a carboy image and its sidecar, mounted by
//! the agent) and `share` (the folder as a read-only virtio-fs share, nothing written).
//!
//! ```sh
//! cargo build --release -p ampoule-krun --example disks --bin ampoule-krun-runner
//! codesign -s - -f --entitlements crates/ampoule-krun/hypervisor.entitlements target/release/ampoule-krun-runner
//! target/release/examples/disks CELL RUNNER IMAGE_FOLDER TREE SCRATCH
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use ampoule_carboy::CarboyWriter;
use ampoule_clone::DiskCloner;
use ampoule_krun::KrunMachine;
use ampoule_sandbox::{
    Access, Cloner, Disk, DiskWriter, Grant, GuestCommand, GuestExit, Machine, World,
};
use sequester_process::System;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [cell, runner, image, tree, scratch] = args.as_slice() else {
        eprintln!("disks: usage: disks disk|share RUNNER IMAGE_FOLDER TREE SCRATCH");
        return ExitCode::from(2);
    };
    match measure(
        cell,
        PathBuf::from(runner),
        Path::new(image),
        Path::new(tree),
        Path::new(scratch),
    ) {
        Ok(run) => {
            println!("{run}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("disks: {error}");
            ExitCode::from(1)
        }
    }
}

fn ms(from: Instant, to: Instant) -> f64 {
    (to - from).as_secs_f64() * 1000.0
}

fn measure(
    cell: &str,
    runner: PathBuf,
    image: &Path,
    tree: &Path,
    scratch: &Path,
) -> Result<String, Box<dyn std::error::Error>> {
    let work = tempfile::tempdir_in(scratch)?;
    let started = Instant::now();
    let (disks, grants, host_bytes) = match cell {
        "disk" => {
            let path = work.path().join("grant.img");
            let made = CarboyWriter.write(tree, &path, &AtomicBool::new(false))?;
            let disk = Disk::of(path, "/data".into());
            (vec![disk], vec![], made.bytes + made.sidecar_bytes)
        }
        "share" => {
            let grant = Grant {
                host: tree.to_path_buf(),
                guest: "/data".into(),
                access: Access::ReadOnly,
            };
            (vec![], vec![grant], 0)
        }
        other => return Err(format!("unknown cell {other}").into()),
    };
    let written = Instant::now();
    let root = DiskCloner::new(work.path().join("copies")).clone_workspace(image)?;
    let machine = KrunMachine::new(Box::<System>::default(), runner);
    let world = World {
        root_image: None,
        image: root.root().to_path_buf(),
        image_digest: "0".repeat(64),
        grants,
        disks,
        memory_mib: 2048,
        cpus: 4,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
    };
    let booting = Instant::now();
    let mut guest = machine.boot(&world)?;
    let booted = Instant::now();
    let out = guest.exec(&GuestCommand::new([
        "sh",
        "-c",
        "find /data -type f -print0 | xargs -0 cat | wc -c",
    ]))?;
    let read = Instant::now();
    guest.stop()?;
    root.delete()?;
    let ok = out.exit == GuestExit::Code(0);
    let guest_bytes: u64 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    Ok(format!(
        r#"{{"write_ms":{:.3},"boot_ms":{:.3},"read_ms":{:.3},"host_bytes":{host_bytes},"guest_bytes":{guest_bytes},"ok":{ok}}}"#,
        ms(started, written),
        ms(booting, booted),
        ms(booted, read),
    ))
}

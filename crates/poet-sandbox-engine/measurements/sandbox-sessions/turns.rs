//! The cost of a turn on the belljar tier, for ADR nbn5's refresh at each command: one guest over a
//! clone of a root folder with `/bin/sh` and a read-only grant of 100,000 files of 64 bytes at `/data`, a first
//! command that is not timed, then five timed commands that each read `/data/turn.txt`. It prints one
//! JSON document, which `turns.toml` beside it reads with ledgerbook's `observe`.
//!
//! ```text
//! turns --runner PATH --workload still|edit --image ROOTFS --scratch DIR --files DIR
//! ```
//!
//! - `still`: nothing changes between the commands; each must read what the file held at the boot.
//! - `edit`: the host writes a new word to the file before each timed command, which must read it.
//!
//! `turn_ms` is the mean of the five commands, from the request to the answer. The runner must be
//! signed with the hypervisor entitlement. The root is an APFS clone made before the boot and removed
//! after the stop, neither timed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use poet_proc_process::System;
use poet_sandbox::{boot_checked, Access, Grant, GuestCommand, GuestExit, World};
use poet_sandbox_engine::BelljarMachine;

const TURNS: usize = 5;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    if let Err(message) = run(&words) {
        eprintln!("turns: {message}");
        std::process::exit(1);
    }
}

fn flag(words: &[String], name: &str) -> Result<String, String> {
    words
        .chunks(2)
        .find(|pair| pair[0] == name)
        .and_then(|pair| pair.get(1).cloned())
        .ok_or_else(|| format!("{name} is needed"))
}

/// 100,000 files of 64 bytes, 100 to a folder, made once.
fn files(dir: &Path) -> Result<(), String> {
    let made = dir.join(".made");
    if made.exists() {
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(dir);
    for i in 0..100_000 {
        let folder = dir.join(format!("d{:04}", i / 100));
        if i % 100 == 0 {
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        }
        std::fs::write(folder.join(format!("f{:03}.txt", i % 100)), [b'x'; 64])
            .map_err(|e| e.to_string())?;
    }
    std::fs::write(made, "").map_err(|e| e.to_string())
}

/// A word no earlier run wrote.
fn word(n: usize) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("turn-{}-{nanos}-{n}", std::process::id())
}

fn run(words: &[String]) -> Result<(), String> {
    let workload = flag(words, "--workload")?;
    let (edit, write) = match workload.as_str() {
        "still" => (false, false),
        "edit" => (true, false),
        "write" => (false, true),
        other => return Err(format!("--workload is still, edit or write, not {other}")),
    };
    let scratch = PathBuf::from(flag(words, "--scratch")?);
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let data = PathBuf::from(flag(words, "--files")?);
    files(&data)?;
    let data = std::fs::canonicalize(&data).map_err(|e| e.to_string())?;
    let turn = data.join("turn.txt");
    let root = scratch.join(format!("root-{}", std::process::id()));
    let cloned = Command::new("cp")
        .args(["-c", "-R", "-p"])
        .arg(flag(words, "--image")?)
        .arg(&root)
        .status()
        .map_err(|e| e.to_string())?;
    if !cloned.success() {
        return Err("the image could not be cloned".into());
    }
    let mut expected = word(0);
    std::fs::write(&turn, &expected).map_err(|e| e.to_string())?;
    let world = World {
        root_image: None,
        image: root.clone(),
        image_digest: "0".repeat(64),
        grants: vec![Grant {
            host: data,
            guest: "/data".into(),
            access: Access::ReadOnly,
        }],
        memory_mib: 2048,
        cpus: 4,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
        disks: vec![],
    };
    let machine = BelljarMachine::new(
        Box::<System>::default(),
        PathBuf::from(flag(words, "--runner")?),
    );
    let (mut guest, _) =
        boot_checked(&machine, &world, &poet_sandbox_engine::build()).map_err(|e| e.to_string())?;
    let first = guest
        .exec(&GuestCommand::new(["true"]))
        .map_err(|e| e.to_string())?;
    let mut ok = first.exit == GuestExit::Code(0);
    let mut total = 0.0;
    for n in 1..=TURNS {
        if edit {
            expected = word(n);
            std::fs::write(&turn, &expected).map_err(|e| e.to_string())?;
        }
        let started = Instant::now();
        // A writing command leaves a file in the root, so the next command's world holds it.
        let command = if write {
            GuestCommand::new([
                "sh".to_string(),
                "-c".to_string(),
                format!("echo {n} > /tmp/written; cat /data/turn.txt"),
            ])
        } else {
            GuestCommand::new(["cat", "/data/turn.txt"])
        };
        let outcome = guest.exec(&command).map_err(|e| e.to_string())?;
        total += started.elapsed().as_secs_f64() * 1000.0;
        let seen = outcome.exit == GuestExit::Code(0) && outcome.stdout == expected.as_bytes();
        if !seen {
            eprintln!(
                "turns: turn {n} read {:?}, not {expected:?}",
                String::from_utf8_lossy(&outcome.stdout)
            );
        }
        ok &= seen;
    }
    guest.stop().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    println!(
        "{{\"turn_ms\": {:.3}, \"ok\": {}}}",
        total / TURNS as f64,
        ok
    );
    Ok(())
}

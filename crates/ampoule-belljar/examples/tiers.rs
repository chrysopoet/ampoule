//! One guest's life on one tier, through the machine port, for ADR nbn5's comparison: the boot until
//! the guest answers and passes the start checks, one workload, the stop and its peak footprint. It
//! prints one JSON document, which `tiers.toml` beside it reads with ledgerbook's `observe`.
//!
//! ```text
//! tiers run --tier microvm|belljar --workload start|read|build --image ROOTFS --scratch DIR
//!           --krun-runner PATH --belljar-runner PATH [--files DIR] [--build-root DIR]
//! tiers build-root --userland DIR --rust DIR --project DIR --agent FILE --to DIR
//! ```
//!
//! - `start`: a clone of the guest image, then `true`.
//! - `read`: the clone, with a folder of 100,000 files of 64 bytes (`--files`, made there when it is
//!   not) as a read-only grant at `/data`, then `find /data -type f | xargs cat | wc -c`.
//! - `build`: a clone of `--build-root`, made once by `build-root` from potion's userland and Rust
//!   packs, a project at `/work/<name>` and the guest image's agent, then a cold
//!   `cargo build --release --offline` of the project. Clone it on the same case-sensitive volume as
//!   the packs (`--scratch`), since the userland holds names that differ only in case.
//!
//! The runners must be signed with the hypervisor entitlement. Each root is an APFS clone made before
//! the boot and removed after the stop, neither timed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use ampoule_belljar::BelljarMachine;
use ampoule_krun::KrunMachine;
use ampoule_sandbox::{boot_checked, Access, Grant, GuestCommand, GuestExit, Machine, World};
use sequester_process::System;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let result = match words.first().map(String::as_str) {
        Some("run") => run(&Flags::new(&words[1..])),
        Some("build-root") => build_root(&Flags::new(&words[1..])),
        _ => Err("tiers run ... | tiers build-root ... (see the source's comment)".to_string()),
    };
    if let Err(message) = result {
        eprintln!("tiers: {message}");
        std::process::exit(1);
    }
}

struct Flags(Vec<(String, String)>);

impl Flags {
    fn new(words: &[String]) -> Flags {
        Flags(
            words
                .chunks(2)
                .map(|pair| (pair[0].clone(), pair.get(1).cloned().unwrap_or_default()))
                .collect(),
        )
    }
    fn get(&self, name: &str) -> Result<String, String> {
        self.0
            .iter()
            .find(|(flag, _)| flag == name)
            .map(|(_, value)| value.clone())
            .ok_or_else(|| format!("{name} is needed"))
    }
    fn path(&self, name: &str) -> Result<PathBuf, String> {
        self.get(name).map(PathBuf::from)
    }
}

fn shell(program: &str, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} {args:?} failed: {status}"))
    }
}

/// An APFS clone of `from` at `to`.
fn clone(from: &Path, to: &Path) -> Result<(), String> {
    shell(
        "cp",
        &[
            "-c".as_ref(),
            "-R".as_ref(),
            "-p".as_ref(),
            from.as_os_str(),
            to.as_os_str(),
        ],
    )
}

/// The machine's load average over the last minute.
fn load_1m() -> Result<f64, String> {
    let out = Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .map_err(|e| e.to_string())?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| "no load average".to_string())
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

fn build_root(flags: &Flags) -> Result<(), String> {
    let to = flags.path("--to")?;
    let project = flags.path("--project")?;
    let name = project.file_name().ok_or("--project names a folder")?;
    clone(&flags.path("--userland")?, &to)?;
    for folder in ["usr/local", "tmp", "root", "work"] {
        std::fs::create_dir_all(to.join(folder)).map_err(|e| e.to_string())?;
    }
    let rust = flags.path("--rust")?;
    clone(&rust.join("cargo"), &to.join("usr/local/cargo"))?;
    clone(&rust.join("rustup"), &to.join("usr/local/rustup"))?;
    clone(&project, &to.join("work").join(name))?;
    // The microVM boots the agent as its first process; `sbin` is a link to `usr/bin` in the userland.
    std::fs::copy(flags.path("--agent")?, to.join("usr/bin/ampoule-agent"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn run(flags: &Flags) -> Result<(), String> {
    let tier = flags.get("--tier")?;
    let workload = flags.get("--workload")?;
    let scratch = flags.path("--scratch")?;
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let root = scratch.join(format!("root-{}", std::process::id()));
    let (source, memory_mib, cpus) = match workload.as_str() {
        "build" => (flags.path("--build-root")?, 8192, 14),
        _ => (flags.path("--image")?, 2048, 4),
    };
    clone(&source, &root)?;
    let mut grants = vec![];
    if workload == "read" {
        let dir = flags.path("--files")?;
        files(&dir)?;
        grants.push(Grant {
            host: std::fs::canonicalize(&dir).map_err(|e| e.to_string())?,
            guest: "/data".into(),
            access: Access::ReadOnly,
        });
    }
    let world = World {
        root_image: None,
        image: root.clone(),
        image_digest: "0".repeat(64),
        grants,
        memory_mib,
        cpus,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
        disks: vec![],
    };
    let (machine, build): (Box<dyn Machine>, String) = match tier.as_str() {
        "microvm" => (
            Box::new(KrunMachine::new(
                Box::<System>::default(),
                flags.path("--krun-runner")?,
            )),
            format!("ampoule-agent {}", env!("CARGO_PKG_VERSION")),
        ),
        "belljar" => (
            Box::new(BelljarMachine::new(
                Box::<System>::default(),
                flags.path("--belljar-runner")?,
            )),
            ampoule_belljar::build(),
        ),
        other => return Err(format!("--tier is microvm or belljar, not {other}")),
    };
    let command = match workload.as_str() {
        "start" => GuestCommand::new(["true"]),
        "read" => GuestCommand::new(["sh", "-c", "find /data -type f | xargs cat | wc -c"]),
        "build" => {
            let project = flags.get("--project")?;
            let mut command =
                GuestCommand::new(["cargo", "build", "--release", "--offline", "--quiet"]);
            command.dir = Some(format!("/work/{project}"));
            command.env = [
                ("HOME", "/root"),
                (
                    "PATH",
                    "/usr/local/rustup/toolchains/1.100.1-aarch64-unknown-linux-gnu/bin:/usr/local/cargo/bin:/usr/bin:/bin",
                ),
                ("CARGO_HOME", "/usr/local/cargo"),
                ("CARGO_TARGET_DIR", "/tmp/target"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
            command
        }
        other => return Err(format!("--workload is start, read or build, not {other}")),
    };
    let load = load_1m()?;
    let started = Instant::now();
    let (mut guest, _) = boot_checked(&*machine, &world, &build).map_err(|e| e.to_string())?;
    let booted = Instant::now();
    let outcome = guest.exec(&command).map_err(|e| e.to_string())?;
    let ran = Instant::now();
    let usage = guest.stop().map_err(|e| e.to_string())?;
    let stopped = Instant::now();
    let _ = std::fs::remove_dir_all(&root);
    let ok = outcome.exit == GuestExit::Code(0);
    if !ok {
        eprintln!(
            "tiers: the workload ended {:?}: {}",
            outcome.exit,
            String::from_utf8_lossy(&outcome.stderr)
        );
    }
    let ms = |from: Instant, to: Instant| to.duration_since(from).as_secs_f64() * 1000.0;
    let mib = |bytes: Option<u64>| bytes.map_or(-1.0, |b| b as f64 / (1024.0 * 1024.0));
    println!(
        "{{\"boot_ms\": {:.3}, \"exec_ms\": {:.3}, \"stop_ms\": {:.3}, \"total_ms\": {:.3}, \"peak_footprint_mib\": {:.3}, \"load_1m\": {}, \"stdout\": {:?}, \"ok\": {}}}",
        ms(started, booted),
        ms(booted, ran),
        ms(ran, stopped),
        ms(started, stopped),
        mib(usage.peak_footprint),
        load,
        String::from_utf8_lossy(&outcome.stdout).trim(),
        ok
    );
    Ok(())
}

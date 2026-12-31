//! A swarm through the machine port, for the clone ADR's figures: a guest keeps a command that
//! fills its memory and waits for its standard input, then `--count` clones of it start at once,
//! each in a runner of its own, each writing `--write` MiB of that memory and ending. Or, with
//! `--fresh`, as many guests each boot and run the same program from its start, one after another.
//! It prints one JSON document, which `swarm.toml` beside it reads with ledgerbook's `observe`.
//!
//! ```text
//! swarm --image ROOTFS --scratch DIR --runner PATH --count N [--mib M] [--write W] [--fresh]
//! ```
//!
//! The program is belljar's test program `pause`, put in a clone of a root folder with `/bin/sh` at
//! `/usr/local/bin/pause`. The runner must be signed with the hypervisor entitlement. The root's
//! clone is made before the boot and removed after the stop, neither timed.

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    eprintln!("swarm: the measurement needs macOS on Apple silicon");
    std::process::exit(1);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() {
    if let Err(message) = mac::main() {
        eprintln!("swarm: {message}");
        std::process::exit(1);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Instant;

    use poet_proc_process::System;
    use poet_sandbox::{
        boot_checked, CloneCommand, GuestCommand, GuestExit, KeepOutcome, Machine, Usage, World,
    };
    use poet_sandbox_engine::BelljarMachine;

    const MIB: f64 = (1u64 << 20) as f64;

    fn flag(words: &[String], name: &str) -> Option<String> {
        words
            .iter()
            .position(|w| w == name)
            .and_then(|i| words.get(i + 1))
            .cloned()
    }

    fn needed(words: &[String], name: &str) -> Result<String, String> {
        flag(words, name).ok_or_else(|| format!("{name} is needed"))
    }

    fn number(words: &[String], name: &str, default: u64) -> Result<u64, String> {
        flag(words, name).map_or(Ok(default), |v| {
            v.parse().map_err(|_| format!("{name} is a number"))
        })
    }

    /// The machine's load average over the last minute.
    fn load_1m() -> f64 {
        Command::new("sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse().ok()))
            .unwrap_or(-1.0)
    }

    /// A clone of the root folder with `pause` in it.
    fn root(image: &Path, scratch: &Path) -> Result<PathBuf, String> {
        let to = scratch.join(format!("swarm-root-{}", std::process::id()));
        let status = Command::new("cp")
            .args(["-c", "-R", "-p"])
            .arg(image)
            .arg(&to)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("the image could not be cloned".into());
        }
        let program = to.join("usr/local/bin/pause");
        std::fs::create_dir_all(
            program
                .parent()
                .expect("sandbox measurement requires a valid workspace"),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(&program, poet_vm_testkit::PAUSE).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
        Ok(to)
    }

    fn world(root: &Path) -> World {
        World {
            root_image: None,
            image: root.to_path_buf(),
            image_digest: "0".repeat(64),
            grants: vec![],
            memory_mib: 512,
            cpus: 1,
            relay: None,
            trust: None,
            ports: vec![],
            proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
            overlay: None,
            disks: vec![],
        }
    }

    fn peak(usage: &Usage) -> f64 {
        usage.peak_footprint.map_or(-1.0, |b| b as f64 / MIB)
    }

    fn ms(from: Instant) -> f64 {
        from.elapsed().as_secs_f64() * 1000.0
    }

    pub fn main() -> Result<(), String> {
        let words: Vec<String> = std::env::args().skip(1).collect();
        let image = PathBuf::from(needed(&words, "--image")?);
        let scratch = PathBuf::from(needed(&words, "--scratch")?);
        let runner = PathBuf::from(needed(&words, "--runner")?);
        let count = number(&words, "--count", 1)?;
        let mib = number(&words, "--mib", 64)?;
        let write = number(&words, "--write", 1)?;
        let fresh = words.iter().any(|w| w == "--fresh");
        std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
        let root = root(&image, &scratch)?;
        let machine = BelljarMachine::new(Box::<System>::default(), &runner);
        let load = load_1m();
        let result = if fresh {
            fresh_worlds(&machine, &root, count, mib, write)
        } else {
            clones(&machine, &root, count, mib, write)
        };
        let _ = std::fs::remove_dir_all(&root);
        let mut report = result?;
        report.push_str(&format!(", \"load_1m\": {load}}}"));
        println!("{report}");
        Ok(())
    }

    /// A guest keeps `pause MIB`; `count` clones of it start at once, each writing `write` MiB.
    fn clones(
        machine: &dyn Machine,
        root: &Path,
        count: u64,
        mib: u64,
        write: u64,
    ) -> Result<String, String> {
        let (mut guest, _) = boot_checked(machine, &world(root), &poet_sandbox_engine::build())
            .map_err(|e| e.to_string())?;
        let started = Instant::now();
        let kept = guest
            .keep(&GuestCommand::new(["pause", &mib.to_string()]))
            .map_err(|e| e.to_string())?;
        let keep_ms = ms(started);
        let KeepOutcome::Kept(source) = kept else {
            return Err(format!("the command was not kept: {kept:?}"));
        };
        let mut ok = source.output == format!("ready {mib}\n").into_bytes();
        let input = format!("w {write}");
        let swarm = Instant::now();
        let mut runs = vec![];
        for _ in 0..count {
            let run = guest
                .start_clone(&source, &CloneCommand::new(input.clone()))
                .map_err(|e| e.to_string())?;
            runs.push((Instant::now(), run));
        }
        let start_ms = ms(swarm);
        let mut peaks = vec![];
        let mut first_clone_ms = 0.0;
        for (n, (_, run)) in runs.into_iter().enumerate() {
            let (outcome, usage) = run.wait().map_err(|e| e.to_string())?;
            if n == 0 {
                first_clone_ms = ms(swarm);
            }
            ok &= outcome.exit == GuestExit::Code(0)
                && outcome.stdout == format!("read {}\n", input.len()).into_bytes();
            peaks.push(peak(&usage));
        }
        let swarm_ms = ms(swarm);
        let source_usage = guest.stop().map_err(|e| e.to_string())?;
        let total: f64 = peaks.iter().sum();
        ok &= peaks.iter().all(|p| *p > 0.0);
        Ok(format!(
            "{{\"keep_ms\": {keep_ms:.3}, \"start_ms\": {start_ms:.3}, \"first_clone_ms\": {first_clone_ms:.3}, \"swarm_ms\": {swarm_ms:.3}, \"per_clone_ms\": {:.3}, \"total_mib\": {total:.3}, \"per_clone_mib\": {:.3}, \"kept_mib\": {:.3}, \"source_mib\": {:.3}, \"ok\": {ok}",
            swarm_ms / count as f64,
            total / count as f64,
            source.memory as f64 / MIB,
            peak(&source_usage),
        ))
    }

    /// `count` guests, one after another, each booted to run `pause MIB` from its start with the
    /// same input as a clone's: the worlds a swarm of clones saves.
    fn fresh_worlds(
        machine: &dyn Machine,
        root: &Path,
        count: u64,
        mib: u64,
        write: u64,
    ) -> Result<String, String> {
        let mut peaks = vec![];
        let mut ok = true;
        let mut first_clone_ms = 0.0;
        let swarm = Instant::now();
        for n in 0..count {
            let one = Instant::now();
            let (mut guest, _) = boot_checked(machine, &world(root), &poet_sandbox_engine::build())
                .map_err(|e| e.to_string())?;
            let line = format!("printf 'w {write}' | pause {mib}");
            let outcome = guest
                .exec(&GuestCommand::new(["sh", "-c", &line]))
                .map_err(|e| e.to_string())?;
            let usage = guest.stop().map_err(|e| e.to_string())?;
            if n == 0 {
                first_clone_ms = ms(one);
            }
            ok &= outcome.exit == GuestExit::Code(0);
            peaks.push(peak(&usage));
        }
        let swarm_ms = ms(swarm);
        let total: f64 = peaks.iter().sum();
        ok &= peaks.iter().all(|p| *p > 0.0);
        Ok(format!(
            "{{\"first_clone_ms\": {first_clone_ms:.3}, \"swarm_ms\": {swarm_ms:.3}, \"per_clone_ms\": {:.3}, \"total_mib\": {total:.3}, \"per_clone_mib\": {:.3}, \"ok\": {ok}",
            swarm_ms / count as f64,
            total / count as f64,
        ))
    }
}

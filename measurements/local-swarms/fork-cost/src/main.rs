//! What a fork of a session costs now, per layer, for the local-swarms goal (`fork-cost-baseline`
//! in the plan). It prints one JSON document per run, which the specs beside it read with
//! ledgerbook's `observe`.
//!
//! ```text
//! fork-cost session --pack PACK --runner RUNNER --scratch DIR --count N
//!                   [--ceiling-mib M] [--beside-port P] [--fork-estimate-mib E]
//!                   [--generate TOKENS] [--tool-repeat K] [--priority NAME]
//! fork-cost layers  --pack PACK --dir DIR --count N [--write-kib K]
//! ```
//!
//! `session`: a belljar guest over the userland pack, with a small git repository at `/work`, keeps
//! `sh` waiting at `/work`; `count` clones of it start at once, each running a read-only tool call
//! (`git status` and `ls`, `--tool-repeat` times); then `count` more start a `sleep` and are
//! discarded. With `--ceiling-mib`, damper holds that budget: it admits the model server listening
//! on `--beside-port` and the session as real work, and each clone as speculation costing
//! `--fork-estimate-mib`; a refusal is reported, or ends the run. The measured memory of the model
//! server, the keeping guest and every clone is summed against the ceiling (`within_ceiling`). With
//! `--generate`, the model server generates that many tokens alone and again while the clones run,
//! and `tps_slowdown` is the share of its speed they took. Every clone runs at `--priority`
//! (`normal`, `utility` or `background`, the default, as a fork on a predicted call). Disk is the growth of the used bytes of
//! the volume that holds `--scratch`, which the spec gives a disk image of its own.
//!
//! `layers`: `count` carboy layers over the pack's image, each made, written `--write-kib` KiB and
//! flushed, then dropped and removed.

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    eprintln!("fork-cost: the measurement needs macOS on Apple silicon");
    std::process::exit(1);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let result = match words.first().map(String::as_str) {
        Some("session") => mac::session(&words[1..]),
        Some("layers") => mac::layers(&words[1..]),
        _ => Err("the first word is `session` or `layers`".into()),
    };
    match result {
        Ok(report) => println!("{report}"),
        Err(message) => {
            eprintln!("fork-cost: {message}");
            std::process::exit(1);
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use ampoule_belljar::BelljarMachine;
    use ampoule_sandbox::{
        boot_checked, CloneCommand, ClonePriority, GuestCommand, GuestExit, KeepOutcome, Usage,
        World,
    };
    use damper::{Admission, Amount, BudgetSpec, Class, Consumer, Cost, Damper, Permit, Request};
    use damper_fs::{FileHold, FileLedger};
    use damper_macos::MacSystem;
    use sequester_process::System;

    const MIB: f64 = (1u64 << 20) as f64;

    /// damper, holding the run's budget: the RAM ceiling and the whole disk image, with no reserve,
    /// since the model server's memory is fixed once it has loaded (its context is allocated at the
    /// start) and nothing else real grows during a run. Its ledger is the run's own, so permits of
    /// other programs on the machine do not move the figures.
    struct Gate {
        damper: Damper<FileLedger, MacSystem>,
    }

    impl Gate {
        fn new(ledger: &Path, volume: &Path, ceiling_mib: f64) -> Result<Gate, String> {
            let budget = BudgetSpec {
                memory: Amount::Bytes(ceiling_mib as u64 * (1 << 20)),
                memory_reserve: Amount::Bytes(0),
                disk: Amount::Percent(100),
                disk_reserve: Amount::Bytes(0),
            };
            let system = MacSystem::new(volume).map_err(|e| e.to_string())?;
            Ok(Gate {
                damper: Damper::new(FileLedger::at(ledger), system, budget),
            })
        }

        /// A permit, or the code of damper's reason for refusing.
        fn admit(
            &self,
            consumer: &str,
            class: Class,
            memory_mib: f64,
            disk_mib: f64,
        ) -> Result<Result<Permit<FileHold>, &'static str>, String> {
            let consumer = Consumer::parse(consumer).map_err(|e| e.to_string())?;
            let cost = Cost::new((memory_mib * MIB) as u64, (disk_mib * MIB) as u64);
            match self
                .damper
                .admit(&Request::new(consumer, class, cost))
                .map_err(|e| e.to_string())?
            {
                Admission::Admitted(permit) => Ok(Ok(permit)),
                Admission::Refused(refusal) => Ok(Err(refusal.reason.code())),
            }
        }
    }

    /// What the keeping guest is admitted for: its runner, and the disk of a kept session.
    const SESSION_MIB: f64 = 64.0;
    const SESSION_DISK_MIB: f64 = 768.0;
    /// The disk a fork is admitted for.
    const FORK_DISK_MIB: f64 = 1.0;

    /// What each clone of the session runs: a read-only tool call, as an agent's fork would.
    const TOOL_CALL: &str =
        "git --no-optional-locks -c core.preloadIndex=false status --short >/dev/null && ls -la >/dev/null && echo ok\n";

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

    /// The priority every clone runs at: `--priority`, by default the lowest, as a fork on a
    /// predicted call.
    fn priority(words: &[String]) -> Result<ClonePriority, String> {
        match flag(words, "--priority") {
            Some(name) => ClonePriority::from_name(&name)
                .ok_or_else(|| "--priority is normal, utility or background".into()),
            None => Ok(ClonePriority::Background),
        }
    }

    fn ms(from: Instant) -> f64 {
        from.elapsed().as_secs_f64() * 1000.0
    }

    fn peak(usage: &Usage) -> f64 {
        usage.peak_footprint.map_or(0.0, |b| b as f64 / MIB)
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

    /// The used bytes of the volume that holds `path`.
    fn used_bytes(path: &Path) -> Result<u64, String> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c.as_ptr(), &mut s) } != 0 {
            return Err(format!("statfs {}", path.display()));
        }
        Ok((s.f_blocks - s.f_bfree) * u64::from(s.f_bsize))
    }

    /// The physical footprint of a process now, in MiB.
    fn footprint_mib(pid: i32) -> Option<f64> {
        let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        let got = unsafe {
            libc::proc_pid_rusage(
                pid,
                libc::RUSAGE_INFO_V4,
                (&mut info as *mut libc::rusage_info_v4).cast(),
            )
        };
        (got == 0).then(|| info.ri_phys_footprint as f64 / MIB)
    }

    /// The process listening on a local TCP port, such as the model server beside the swarm.
    fn listener(port: u64) -> Result<i32, String> {
        let out = Command::new("lsof")
            .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])
            .output()
            .map_err(|e| e.to_string())?;
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .and_then(|l| l.trim().parse().ok())
            .ok_or_else(|| format!("nothing listens on port {port}"))
    }

    /// A small git repository with a few commits, in the guest's upper folder at `/work`.
    fn work_repository(upper: &Path) -> Result<(), String> {
        let work = upper.join("work");
        std::fs::create_dir_all(work.join("src")).map_err(|e| e.to_string())?;
        for n in 0..64 {
            std::fs::write(
                work.join("src").join(format!("f{n}.rs")),
                format!("pub fn f{n}() -> u32 {{ {n} }}\n").repeat(40),
            )
            .map_err(|e| e.to_string())?;
        }
        let git = |args: &[&str]| -> Result<(), String> {
            let status = Command::new("git")
                .args(["-c", "user.name=m", "-c", "user.email=m@m", "-C"])
                .arg(&work)
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()
                .map_err(|e| e.to_string())?;
            status
                .success()
                .then_some(())
                .ok_or_else(|| format!("git {args:?} failed"))
        };
        git(&["init", "-q"])?;
        git(&["add", "."])?;
        git(&["commit", "-q", "-m", "one"])?;
        std::fs::write(work.join("src/f0.rs"), "changed\n").map_err(|e| e.to_string())?;
        Ok(())
    }

    fn world(pack: &Path, upper: &Path) -> World {
        World {
            root_image: Some(pack.to_path_buf()),
            image: upper.to_path_buf(),
            image_digest: "0".repeat(64),
            grants: vec![],
            memory_mib: 512,
            cpus: 1,
            relay: None,
            trust: None,
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            overlay: None,
            disks: vec![],
        }
    }

    pub fn session(words: &[String]) -> Result<String, String> {
        let pack = PathBuf::from(needed(words, "--pack")?);
        let runner = PathBuf::from(needed(words, "--runner")?);
        let scratch = PathBuf::from(needed(words, "--scratch")?);
        let count = number(words, "--count", 1)?;
        let ceiling = number(words, "--ceiling-mib", 0)? as f64;
        let estimate = number(words, "--fork-estimate-mib", 16)? as f64;
        let priority = priority(words)?;
        let beside_mib = match flag(words, "--beside-port") {
            Some(p) => {
                let port = p.parse().map_err(|_| "--beside-port is a number")?;
                footprint_mib(listener(port)?).ok_or("the model server's footprint")?
            }
            None => 0.0,
        };
        let run = scratch.join(format!("session-{}", std::process::id()));
        let upper = run.join("upper");
        let sockets = run.join("sockets");
        std::fs::create_dir_all(&upper).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&sockets).map_err(|e| e.to_string())?;
        work_repository(&upper)?;
        let load = load_1m();
        let s = Session {
            port: flag(words, "--beside-port").and_then(|p| p.parse().ok()),
            generate: number(words, "--generate", 0)?,
            tool_repeat: number(words, "--tool-repeat", 1)?.max(1),
            priority,
        };
        let ledger = run.join("ledger");
        let result = measure_session(
            &s, &pack, &runner, &upper, &sockets, &scratch, &ledger, count, ceiling, estimate,
            beside_mib,
        );
        let _ = std::fs::remove_dir_all(&run);
        let report = result?;
        Ok(format!("{report}, \"load_1m\": {load}}}"))
    }

    /// What runs beside the swarm, and what each clone runs.
    struct Session {
        /// The model server's port.
        port: Option<u64>,
        /// Tokens the model server generates alone, then again while the swarm runs; 0 for none.
        generate: u64,
        /// How many times each clone makes the tool call.
        tool_repeat: u64,
        /// The priority every clone runs at.
        priority: ClonePriority,
    }

    /// A clone's standard input: the tool call, `repeat` times, then `ok`.
    fn tool_input(repeat: u64) -> String {
        let call = TOOL_CALL.trim_end().trim_end_matches(" && echo ok");
        format!("i=0; while [ $i -lt {repeat} ]; do {call} || exit 1; i=$((i+1)); done; echo ok\n")
    }

    /// Asks the model server for `tokens` tokens and gives its tokens per second.
    fn generate(port: u64, tokens: u64) -> Result<f64, String> {
        let body = format!(
            "{{\"prompt\": \"Write a long story about a lighthouse keeper.\", \"n_predict\": {tokens}, \"ignore_eos\": true, \"cache_prompt\": false}}"
        );
        let out = Command::new("curl")
            .args(["-s", "-X", "POST", "-H", "Content-Type: application/json"])
            .args(["--data-binary", &body])
            .arg(format!("http://127.0.0.1:{port}/completion"))
            .output()
            .map_err(|e| e.to_string())?;
        tokens_per_second(&String::from_utf8_lossy(&out.stdout))
    }

    /// The tokens per second in the model server's answer to `/completion`: its
    /// `timings.predicted_per_second`.
    fn tokens_per_second(text: &str) -> Result<f64, String> {
        let key = "\"predicted_per_second\":";
        let at = text
            .find(key)
            .ok_or_else(|| format!("the model server gave no timings: {text}"))?;
        text[at + key.len()..]
            .trim_start()
            .split([',', '}'])
            .next()
            .and_then(|v| v.trim().parse().ok())
            .ok_or_else(|| "the model server's timings are not a number".into())
    }

    #[allow(clippy::too_many_arguments)]
    fn measure_session(
        s: &Session,
        pack: &Path,
        runner: &Path,
        upper: &Path,
        sockets: &Path,
        scratch: &Path,
        ledger: &Path,
        count: u64,
        ceiling: f64,
        estimate: f64,
        beside_mib: f64,
    ) -> Result<String, String> {
        // damper admits the model server and the session as real work, before the session boots,
        // and each fork as speculation, before it starts. Without a ceiling, nothing is asked.
        let gate = if ceiling > 0.0 {
            Some(Gate::new(ledger, scratch, ceiling)?)
        } else {
            None
        };
        let mut held_real = vec![];
        if let Some(gate) = &gate {
            for (consumer, memory, disk) in [
                ("model-server", beside_mib, 0.0),
                ("session", SESSION_MIB, SESSION_DISK_MIB),
            ] {
                match gate.admit(consumer, Class::Real, memory, disk)? {
                    Ok(permit) => held_real.push(permit),
                    Err(reason) => {
                        return Ok(format!(
                            "{{\"refused\": true, \"reason\": \"{reason}\", \"refused_consumer\": \"{consumer}\", \"beside_mib\": {beside_mib:.3}, \"admitted\": false"
                        ))
                    }
                }
            }
        }
        let admit_fork = |admit_ms: &mut Vec<f64>| -> Result<Option<Permit<FileHold>>, String> {
            let Some(gate) = &gate else {
                return Ok(None);
            };
            let asked = Instant::now();
            let answer = gate.admit("fork", Class::Speculative, estimate, FORK_DISK_MIB)?;
            admit_ms.push(ms(asked));
            answer
                .map(Some)
                .map_err(|reason| format!("damper refused a fork ({reason})"))
        };
        let machine =
            BelljarMachine::new(Box::<System>::default(), runner).with_socket_folder(sockets);
        let used_before = used_bytes(scratch)?;
        let booted = Instant::now();
        let (mut guest, _) = boot_checked(&machine, &world(pack, upper), &ampoule_belljar::build())
            .map_err(|e| e.to_string())?;
        let boot_ms = ms(booted);
        // The same tool call, in the guest itself: what a fork's call is compared with.
        let direct = Instant::now();
        let outcome = guest
            .exec(&GuestCommand {
                dir: Some("/work".into()),
                ..GuestCommand::new(["sh", "-c", TOOL_CALL.trim_end()])
            })
            .map_err(|e| e.to_string())?;
        let exec_tool_ms = ms(direct);
        let mut ok = outcome.exit == GuestExit::Code(0) && outcome.stdout == b"ok\n";
        let kept_at = Instant::now();
        let kept = guest
            .keep(&GuestCommand {
                dir: Some("/work".into()),
                ..GuestCommand::new(["sh"])
            })
            .map_err(|e| e.to_string())?;
        let keep_ms = ms(kept_at);
        let KeepOutcome::Kept(source) = kept else {
            let _ = guest.stop();
            return Err(format!("the shell was not kept: {kept:?}"));
        };
        let kept_mib = source.memory as f64 / MIB;

        // The swarm: every clone runs the tool call.
        let used_kept = used_bytes(scratch)?;
        let input = tool_input(s.tool_repeat);
        let alone_tps = match (s.port, s.generate) {
            (Some(port), n) if n > 0 => {
                generate(port, 8)?;
                generate(port, n)?
            }
            _ => 0.0,
        };
        let swarm = Instant::now();
        let beside = match (s.port, s.generate) {
            (Some(port), n) if n > 0 => Some(std::thread::spawn(move || {
                let started = Instant::now();
                generate(port, n).map(|tps| (tps, ms(started)))
            })),
            _ => None,
        };
        let mut runs = vec![];
        let mut fork_ms = vec![];
        let mut admit_ms = vec![];
        let mut permits = vec![];
        for _ in 0..count {
            let one = Instant::now();
            permits.push(admit_fork(&mut admit_ms)?);
            let run = guest
                .start_clone(
                    &source,
                    &CloneCommand {
                        timeout: Some(Duration::from_secs(300)),
                        priority: s.priority,
                        ..CloneCommand::new(input.clone())
                    },
                )
                .map_err(|e| e.to_string())?;
            fork_ms.push(ms(one));
            runs.push(run);
        }
        let start_ms = ms(swarm);
        let mut peaks = vec![];
        let mut first_result_ms = 0.0;
        let mut tool_ok = 0u64;
        for (n, run) in runs.into_iter().enumerate() {
            let (outcome, usage) = run.wait().map_err(|e| e.to_string())?;
            if n == 0 {
                first_result_ms = ms(swarm);
            }
            if outcome.exit == GuestExit::Code(0) && outcome.stdout.ends_with(b"ok\n") {
                tool_ok += 1;
            } else if tool_ok == 0 && n == 0 {
                eprintln!(
                    "fork-cost: the first clone ended {:?}: {}",
                    outcome.exit,
                    String::from_utf8_lossy(&outcome.stdout)
                );
            }
            peaks.push(peak(&usage));
        }
        let swarm_ms = ms(swarm);
        // A finished fork gives its permit back.
        permits.clear();
        let used_after = used_bytes(scratch)?;
        let (swarm_tps, generate_ms) = match beside {
            Some(thread) => thread
                .join()
                .map_err(|_| "the generation thread panicked")??,
            None => (0.0, 0.0),
        };
        // The swarm outlasted the generation, so every token was made beside it.
        let overlapped = generate_ms > 0.0 && swarm_ms >= generate_ms;
        let ratio = if alone_tps > 0.0 {
            swarm_tps / alone_tps
        } else {
            0.0
        };
        // The share of the model's speed the swarm took: what a bound reads as a median.
        let slowdown = if alone_tps > 0.0 { 1.0 - ratio } else { 0.0 };

        // Discard: as many clones held in a `sleep`, then all interrupted at once.
        let flag = Arc::new(AtomicBool::new(false));
        let mut held = vec![];
        for _ in 0..count {
            permits.push(admit_fork(&mut admit_ms)?);
            held.push(
                guest
                    .start_clone(
                        &source,
                        &CloneCommand {
                            interrupted: Some(flag.clone()),
                            timeout: Some(Duration::from_secs(120)),
                            priority: s.priority,
                            ..CloneCommand::new("sleep 60\n")
                        },
                    )
                    .map_err(|e| e.to_string())?,
            );
        }
        std::thread::sleep(Duration::from_millis(300));
        let discard = Instant::now();
        flag.store(true, Ordering::SeqCst);
        let mut discarded = 0u64;
        for run in held {
            let (outcome, _) = run.wait().map_err(|e| e.to_string())?;
            if matches!(outcome.exit, GuestExit::Interrupted) {
                discarded += 1;
            }
        }
        let discard_ms = ms(discard);
        permits.clear();
        let guest_usage = guest.stop().map_err(|e| e.to_string())?;
        drop(held_real);
        // A refused fork ends the run with an error, so reaching here with damper means it admitted all.
        let admitted = gate.is_some();
        let priority = s.priority.as_str();
        let admit_mean = if admit_ms.is_empty() {
            0.0
        } else {
            admit_ms.iter().sum::<f64>() / admit_ms.len() as f64
        };

        let forks_mib: f64 = peaks.iter().sum();
        let guest_mib = peak(&guest_usage);
        let total_mib = beside_mib + guest_mib + forks_mib;
        let within = ceiling <= 0.0 || total_mib <= ceiling;
        let disk_keep_mib = used_kept.saturating_sub(used_before) as f64 / MIB;
        let disk_mib = used_after.saturating_sub(used_kept) as f64 / MIB;
        ok &= tool_ok == count && discarded == count && peaks.iter().all(|p| *p > 0.0);
        let n = count as f64;
        let fork_mean = fork_ms.iter().sum::<f64>() / n;
        let fork_max = fork_ms.iter().cloned().fold(0.0, f64::max);
        Ok(format!(
            "{{\"refused\": false, \"priority\": \"{priority}\", \"admitted\": {admitted}, \"admit_ms\": {admit_mean:.3}, \"boot_ms\": {boot_ms:.3}, \"exec_tool_ms\": {exec_tool_ms:.3}, \"keep_ms\": {keep_ms:.3}, \"kept_mib\": {kept_mib:.3}, \"fork_ms\": {fork_mean:.3}, \"fork_max_ms\": {fork_max:.3}, \"start_ms\": {start_ms:.3}, \"first_result_ms\": {first_result_ms:.3}, \"swarm_ms\": {swarm_ms:.3}, \"per_fork_mib\": {:.3}, \"forks_mib\": {forks_mib:.3}, \"guest_mib\": {guest_mib:.3}, \"beside_mib\": {beside_mib:.3}, \"total_mib\": {total_mib:.3}, \"ceiling_mib\": {ceiling}, \"within_ceiling\": {within}, \"disk_keep_mib\": {disk_keep_mib:.3}, \"disk_mib\": {disk_mib:.3}, \"disk_per_fork_mib\": {:.3}, \"discard_ms\": {discard_ms:.3}, \"tool_ok\": {tool_ok}, \"alone_tps\": {alone_tps:.3}, \"swarm_tps\": {swarm_tps:.3}, \"tps_ratio\": {ratio:.4}, \"tps_slowdown\": {slowdown:.4}, \"generate_ms\": {generate_ms:.3}, \"overlapped\": {overlapped}, \"ok\": {ok}",
            forks_mib / n,
            disk_mib / n,
        ))
    }

    pub fn layers(words: &[String]) -> Result<String, String> {
        let pack = PathBuf::from(needed(words, "--pack")?);
        let dir = PathBuf::from(needed(words, "--dir")?);
        let count = number(words, "--count", 1)?;
        let write_kib = number(words, "--write-kib", 64)? as usize;
        let run = dir.join(format!("layers-{}", std::process::id()));
        std::fs::create_dir_all(&run).map_err(|e| e.to_string())?;
        let load = load_1m();
        let result = measure_layers(&pack, &run, count, write_kib);
        let _ = std::fs::remove_dir_all(&run);
        Ok(format!("{}, \"load_1m\": {load}}}", result?))
    }

    fn measure_layers(
        pack: &Path,
        run: &Path,
        count: u64,
        write_kib: usize,
    ) -> Result<String, String> {
        use std::os::unix::fs::MetadataExt;
        let mapped = carboy_fs::MappedImage::open(pack).map_err(|e| format!("{e:?}"))?;
        let image = mapped.image();
        let me = std::process::id() as i32;
        let before_mib = footprint_mib(me).unwrap_or(0.0);
        let capacity = carboy::layer::Capacity {
            entries: 1024,
            path_bytes: 64 * 1024,
            extents: 4096,
            data_pages: 4096,
        };
        let data = vec![0x5au8; write_kib * 1024];
        let made = Instant::now();
        let mut layers = vec![];
        let mut fork_ms = vec![];
        for n in 0..count {
            let one = Instant::now();
            let path = run.join(format!("fork{n}.layer"));
            let mut layer = carboy_fs::LayerFile::create(&path, &image, capacity, 64)
                .map_err(|e| format!("{e:?}"))?;
            layer
                .apply(|l| l.create_file(b"scratch.txt", 0o644, 1))
                .map_err(|e| format!("{e:?}"))?;
            layer
                .apply(|l| l.write(b"scratch.txt", 0, &data, 2))
                .map_err(|e| format!("{e:?}"))?;
            layer.flush().map_err(|e| format!("{e:?}"))?;
            fork_ms.push(ms(one));
            layers.push((path, layer));
        }
        let make_ms = ms(made);
        let after_mib = footprint_mib(me).unwrap_or(0.0);
        let mut disk = 0u64;
        for (path, _) in &layers {
            disk += std::fs::metadata(path).map_err(|e| e.to_string())?.blocks() * 512;
        }
        let discard = Instant::now();
        for (path, layer) in layers {
            drop(layer);
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        let discard_ms = ms(discard);
        let n = count as f64;
        let disk_mib = disk as f64 / MIB;
        Ok(format!(
            "{{\"fork_ms\": {:.3}, \"make_ms\": {make_ms:.3}, \"per_fork_mib\": {:.3}, \"disk_per_fork_mib\": {:.3}, \"discard_ms\": {discard_ms:.3}, \"ok\": true",
            fork_ms.iter().sum::<f64>() / n,
            (after_mib - before_mib).max(0.0) / n,
            disk_mib / n,
        ))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn words(line: &str) -> Vec<String> {
            line.split_whitespace().map(String::from).collect()
        }

        #[test]
        fn a_flag_gives_the_word_after_it() {
            let w = words("--pack /p --count 64");
            assert_eq!(flag(&w, "--pack").as_deref(), Some("/p"));
            assert_eq!(flag(&w, "--runner"), None);
            assert_eq!(flag(&words("--pack"), "--pack"), None);
        }

        #[test]
        fn a_needed_flag_that_is_missing_is_refused() {
            assert!(needed(&words("--count 1"), "--pack").is_err());
            assert_eq!(needed(&words("--pack /p"), "--pack").expect("measurement step failed"), "/p");
        }

        #[test]
        fn a_number_has_a_default_and_refuses_a_word() {
            assert_eq!(number(&words(""), "--count", 1).expect("measurement step failed"), 1);
            assert_eq!(number(&words("--count 64"), "--count", 1).expect("measurement step failed"), 64);
            assert!(number(&words("--count many"), "--count", 1).is_err());
            assert!(number(&words("--count -1"), "--count", 1).is_err());
        }

        #[test]
        fn the_priority_is_background_by_default_and_names_one_of_three() {
            assert_eq!(priority(&words("")).expect("measurement step failed"), ClonePriority::Background);
            for name in ["normal", "utility", "background"] {
                let p = priority(&words(&format!("--priority {name}"))).expect("measurement step failed");
                assert_eq!(p.as_str(), name);
            }
            assert!(priority(&words("--priority idle")).is_err());
        }

        #[test]
        fn the_tool_input_repeats_the_call_and_ends_in_ok() {
            let input = tool_input(3);
            assert!(input.contains("-lt 3"));
            assert!(input.contains("git --no-optional-locks"));
            assert!(!input.contains("&& echo ok"));
            assert!(input.ends_with("echo ok\n"));
        }

        #[test]
        fn tokens_per_second_is_read_from_the_timings() {
            let answer = r#"{"content":"x","timings":{"predicted_n":128,"predicted_per_second": 53.25,"predicted_ms":2400}}"#;
            assert_eq!(tokens_per_second(answer).expect("measurement step failed"), 53.25);
            let last = r#"{"timings":{"predicted_per_second":90.5}}"#;
            assert_eq!(tokens_per_second(last).expect("measurement step failed"), 90.5);
        }

        #[test]
        fn an_answer_without_timings_or_with_a_word_is_refused() {
            assert!(tokens_per_second(r#"{"error":"loading model"}"#).is_err());
            assert!(tokens_per_second("").is_err());
            assert!(tokens_per_second(r#"{"predicted_per_second":null}"#).is_err());
        }
    }
}

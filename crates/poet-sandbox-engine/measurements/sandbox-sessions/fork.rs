//! A session tree on the belljar tier, for its ADR's figures: a sandbox session over a userland
//! pack's image runs one read-only tool call, the checksums of the files of `/usr` whose path has
//! the call's word in it (the real call's word is `lib`), after a lead in which the caller does not
//! know the call yet, as a model that is still writing its answer. It prints one JSON document, which `fork.toml` beside it reads with ledgerbook's
//! `observe`.
//!
//! ```text
//! fork --runner PATH --image PACK.IMG --scratch DIR --cell direct|forked|missed [--forks K] [--lead-ms L]
//! ```
//!
//! - `direct`: after the lead, the session runs the real call.
//! - `forked`: at the start of the lead the session keeps the tool where it waits for its call,
//!   and forks it on `K` predicted calls, one of them the real one; after the lead it adopts that
//!   fork, then discards the others.
//! - `missed`: as `forked`, with no prediction right: the adoption misses, the session runs the
//!   real call itself, and every fork is discarded.
//!
//! `time_to_result_ms` runs from the end of the lead, when the real call is known, to its result.
//! `discarded_cpu_ms` is the processor time of the forks whose result was not used, read as the
//! time of this process's children that ended while they were stopped, since each fork runs in a
//! runner process of its own. `total_cpu_ms` is that of every child, from the session's open to
//! its end. The runner must be signed with the hypervisor entitlement.

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    eprintln!("fork: the measurement needs macOS on Apple silicon");
    std::process::exit(1);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() {
    if let Err(message) = mac::main() {
        eprintln!("fork: {message}");
        std::process::exit(1);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use poet_proc_process::System;
    use poet_sandbox::{
        Adoption, EgressRules, ForkRequest, GuestCommand, GuestExit, GuestOutcome, KeepOutcome,
        Request, RootImage, Sandbox, Session,
    };
    use poet_sandbox_clone::DiskCloner;
    use poet_sandbox_engine::BelljarMachine;
    use poet_sandbox_relay::RelayEgress;

    /// The real call, and the wrong predictions a fork may be started on.
    const REAL: &str = "lib";
    const WRONG: [&str; 9] = [
        "bin", "share", "include", "etc", "man", "doc", "sbin", "local", "src",
    ];
    /// The tool, with the call as its first argument or read from its standard input.
    const TOOL: &str = r#"find /usr -type f -path "*$call*" -exec cksum {} + 2>/dev/null | wc -l"#;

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

    /// The processor time, user and system, of this process's children that have ended, in ms.
    fn children_cpu_ms() -> f64 {
        // SAFETY: `getrusage` writes one `rusage` into the zeroed value it is given.
        let usage = unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_CHILDREN, &mut usage);
            usage
        };
        let ms = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
        ms(usage.ru_utime) + ms(usage.ru_stime)
    }

    fn ms(from: Instant) -> f64 {
        from.elapsed().as_secs_f64() * 1000.0
    }

    /// The real call run by the session itself.
    fn direct(session: &mut Session) -> Result<GuestOutcome, String> {
        let script = format!("call=$1; {TOOL}");
        session
            .exec(GuestCommand::new(["sh", "-c", &script, "sh", REAL]))
            .map_err(|e| e.to_string())
    }

    /// Whether the tool answered: it ended with 0 and printed a count above 0.
    fn answered(outcome: &GuestOutcome) -> bool {
        outcome.exit == GuestExit::Code(0)
            && String::from_utf8_lossy(&outcome.stdout)
                .trim()
                .parse::<u64>()
                .is_ok_and(|n| n > 0)
    }

    // Keep host CPU work separate from the child CPU observation.
    fn loaded(
        workers: u64,
        trial: impl FnOnce() -> Result<String, String>,
    ) -> Result<String, String> {
        use std::sync::atomic::{AtomicBool, Ordering};
        if workers == 0 {
            return trial();
        }
        if workers > 12 {
            return Err("at most 12 host workers".into());
        }
        let ready = std::sync::Barrier::new(workers as usize + 1);
        let done = AtomicBool::new(false);
        let end = Instant::now() + Duration::from_secs(10);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    let mut word = 1u64;
                    ready.wait();
                    while !done.load(Ordering::Relaxed) && Instant::now() < end {
                        for _ in 0..1024 {
                            word = std::hint::black_box(word.wrapping_mul(31).wrapping_add(1));
                        }
                    }
                });
            }
            ready.wait();
            let result = trial();
            done.store(true, Ordering::Relaxed);
            if Instant::now() >= end {
                return Err("host load ended before trial".into());
            }
            result
        })
    }

    pub fn main() -> Result<(), String> {
        let words: Vec<String> = std::env::args().skip(1).collect();
        let runner = PathBuf::from(needed(&words, "--runner")?);
        let image = PathBuf::from(needed(&words, "--image")?);
        let scratch = PathBuf::from(needed(&words, "--scratch")?);
        let cell = needed(&words, "--cell")?;
        let forks = number(&words, "--forks", 4)? as usize;
        let lead = Duration::from_millis(number(&words, "--lead-ms", 500)?);
        if !(1..=WRONG.len()).contains(&forks) {
            return Err(format!("--forks is 1 to {}", WRONG.len()));
        }
        let place = scratch.join(format!("fork-{}", std::process::id()));
        let result = loaded(number(&words, "--workers", 0)?, || {
            run(&runner, &image, &place, &cell, forks, lead)
        });
        let _ = std::fs::remove_dir_all(&place);
        println!("{}", result?);
        Ok(())
    }

    fn run(
        runner: &Path,
        image: &Path,
        place: &Path,
        cell: &str,
        forks: usize,
        lead: Duration,
    ) -> Result<String, String> {
        let (project, copies, relays) = (
            place.join("project"),
            place.join("copies"),
            place.join("relays"),
        );
        for folder in [&project, &copies, &relays] {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        std::fs::write(project.join("notes.txt"), "a project").map_err(|e| e.to_string())?;
        let priority = match std::env::var("FORK_PRIORITY").as_deref() {
            Ok("normal") => poet_sandbox::ClonePriority::Normal,
            Ok("background") | Err(std::env::VarError::NotPresent) => {
                poet_sandbox::ClonePriority::Background
            }
            _ => return Err("unknown FORK_PRIORITY".into()),
        };
        let load = load_1m();
        let cloner = DiskCloner::new(&copies);
        let machine = BelljarMachine::new(Box::<System>::default(), runner);
        let egress = RelayEgress::new(&relays);
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_engine::build());
        let cpu_start = children_cpu_ms();
        let mut session = sandbox
            .open(Request {
                source: project,
                grants: vec![],
                rules: EgressRules::new(vec![], vec![], vec![]).map_err(|e| e.to_string())?,
                memory_mib: 512,
                cpus: 1,
                review: vec![],
                skip: vec![],
                skip_ignored: false,
                toolchains: vec![],
                ports: vec![],
                proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
                sockets: vec![],
                terminal: false,
                layer: false,
                seeds: vec![],
                root_image: RootImage {
                    image: image.to_path_buf(),
                    image_digest: "0".repeat(64),
                },
            })
            .map_err(|e| e.to_string())?;
        // The session's first command is not the measured one.
        session
            .exec(GuestCommand::new(["true"]))
            .map_err(|e| e.to_string())?;
        let started = Instant::now();
        let (mut setup_ms, mut discard_ms, mut discarded_cpu_ms) = (0.0, 0.0, 0.0);
        let (outcome, mut ok, time_to_result_ms) = match cell {
            "direct" => {
                std::thread::sleep(lead);
                let known = Instant::now();
                let outcome = direct(&mut session)?;
                (outcome, true, ms(known))
            }
            "forked" | "missed" => {
                let script = format!("echo ready; read call; {TOOL}");
                let kept = session
                    .keep(GuestCommand::new(["sh", "-c", &script]))
                    .map_err(|e| e.to_string())?;
                let KeepOutcome::Kept(source) = kept else {
                    return Err(format!("the tool was not kept: {kept:?}"));
                };
                let calls = (0..forks).map(|n| match (cell, n) {
                    ("forked", 0) => REAL,
                    _ => WRONG[n],
                });
                let mut ids = vec![];
                for call in calls {
                    let mut request = ForkRequest::new(format!("{call}\n"));
                    request.priority = priority;
                    ids.push(session.fork(&source, request).map_err(|e| e.to_string())?);
                }
                setup_ms = ms(started);
                std::thread::sleep(lead.saturating_sub(started.elapsed()));
                let known = Instant::now();
                let cpu_before = children_cpu_ms();
                let real = format!("{REAL}\n");
                let adopted = session
                    .adopt(ids[0], real.as_bytes())
                    .map_err(|e| e.to_string())?;
                let (outcome, expected, cpu_from) = match adopted {
                    Adoption::Matched(end) => (end.outcome, cell == "forked", children_cpu_ms()),
                    Adoption::Missed(_) => (direct(&mut session)?, cell == "missed", cpu_before),
                };
                let time_to_result_ms = ms(known);
                let discarding = Instant::now();
                session.discard(&ids[1..]).map_err(|e| e.to_string())?;
                discard_ms = ms(discarding);
                discarded_cpu_ms = children_cpu_ms() - cpu_from;
                (outcome, expected, time_to_result_ms)
            }
            other => return Err(format!("no cell {other}")),
        };
        ok &= answered(&outcome);
        session.finish().map_err(|e| e.to_string())?;
        let total_cpu_ms = children_cpu_ms() - cpu_start;
        Ok(format!(
            "{{\"time_to_result_ms\": {time_to_result_ms:.3}, \"setup_ms\": {setup_ms:.3}, \"discard_ms\": {discard_ms:.3}, \"discarded_cpu_ms\": {discarded_cpu_ms:.3}, \"total_cpu_ms\": {total_cpu_ms:.3}, \"load_1m\": {load}, \"ok\": {ok}}}"
        ))
    }
}

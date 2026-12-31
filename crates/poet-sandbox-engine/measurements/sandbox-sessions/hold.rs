//! How many forks of a session this machine holds at once, on the belljar tier, for the fork
//! budget's ADR: a sandbox session over a userland pack's image keeps a tool that sleeps for the
//! seconds it reads, and forks it `N` times at once, each holding its process for the same time.
//! It prints one JSON document, which `hold.toml` beside it reads with ledgerbook's `observe`.
//!
//! ```text
//! hold --runner PATH --image PACK.IMG --scratch DIR --forks N [--hold-s S] [--budget-mib M] [--to-limit]
//! ```
//!
//! With `--budget-mib`, the session's fork budget allows that much memory: one fork runs to its
//! end first, so the session has seen what a fork holds, then forks start until the budget refuses
//! one or `N` have started. With `--to-limit`, a fork the machine cannot start ends the forking
//! instead of the run, and its error code is the run's `stopped`. `held` is how many forks ran at
//! once, and `stopped` what stopped them: `count` when `N` started, `budget` when the budget
//! refused one, or the error code of the fork that failed. `per_fork_mib` is the largest peak
//! footprint of one fork, `forks_mib` the sum over the forks held, and `free_drop_mib` how much
//! the machine's free memory fell from before the forks to halfway through their hold. The runner
//! must be signed with the hypervisor entitlement. `ok` says every fork held answered, and that
//! what stopped them was the count, or what the run allowed.

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    eprintln!("hold: the measurement needs macOS on Apple silicon");
    std::process::exit(1);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() {
    if let Err(message) = mac::main() {
        eprintln!("hold: {message}");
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
        Adoption, EgressRules, Error, ForkBudget, ForkRequest, GuestCommand, GuestExit,
        KeepOutcome, Request, RootImage, Sandbox,
    };
    use poet_sandbox_clone::DiskCloner;
    use poet_sandbox_engine::BelljarMachine;
    use poet_sandbox_relay::RelayEgress;

    const MIB: f64 = (1u64 << 20) as f64;

    fn flag(words: &[String], name: &str) -> Option<String> {
        words
            .iter()
            .position(|w| w == name)
            .and_then(|i| words.get(i + 1))
            .cloned()
    }

    fn number(words: &[String], name: &str) -> Result<Option<u64>, String> {
        flag(words, name)
            .map(|v| v.parse().map_err(|_| format!("{name} is a number")))
            .transpose()
    }

    fn needed(words: &[String], name: &str) -> Result<String, String> {
        flag(words, name).ok_or_else(|| format!("{name} is needed"))
    }

    fn sysctl(name: &str) -> f64 {
        Command::new("sysctl")
            .args(["-n", name])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
            .unwrap_or(-1.0)
    }

    /// The machine's free memory, in MiB.
    fn free_mib() -> f64 {
        sysctl("vm.page_free_count") * sysctl("hw.pagesize") / MIB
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

    pub fn main() -> Result<(), String> {
        let words: Vec<String> = std::env::args().skip(1).collect();
        let runner = PathBuf::from(needed(&words, "--runner")?);
        let image = PathBuf::from(needed(&words, "--image")?);
        let scratch = PathBuf::from(needed(&words, "--scratch")?);
        let forks = number(&words, "--forks")?.ok_or("--forks is needed")?;
        let hold_s = number(&words, "--hold-s")?.unwrap_or(5);
        let budget_mib = number(&words, "--budget-mib")?;
        let place = scratch.join(format!("hold-{}", std::process::id()));
        let to_limit = words.iter().any(|w| w == "--to-limit");
        let result = run(&runner, &image, &place, forks, hold_s, budget_mib, to_limit);
        let _ = std::fs::remove_dir_all(&place);
        println!("{}", result?);
        Ok(())
    }

    fn run(
        runner: &Path,
        image: &Path,
        place: &Path,
        forks: u64,
        hold_s: u64,
        budget_mib: Option<u64>,
        to_limit: bool,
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
        let load = load_1m();
        let cloner = DiskCloner::new(&copies);
        let machine = BelljarMachine::new(Box::<System>::default(), runner);
        let egress = RelayEgress::new(&relays);
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_engine::build());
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
        let kept = session
            .keep(GuestCommand::new([
                "sh",
                "-c",
                "echo ready; read seconds; sleep \"$seconds\"; echo held",
            ]))
            .map_err(|e| e.to_string())?;
        let KeepOutcome::Kept(source) = kept else {
            return Err(format!("the tool was not kept: {kept:?}"));
        };
        if let Some(mib) = budget_mib {
            // One fork to its end, so the session has seen what a fork holds.
            let probe = session
                .fork(&source, ForkRequest::new("0\n"))
                .map_err(|e| e.to_string())?;
            if !matches!(
                session.adopt(probe, b"0\n").map_err(|e| e.to_string())?,
                Adoption::Matched(_)
            ) {
                return Err("the probe fork missed".to_string());
            }
            session.set_fork_budget(ForkBudget {
                memory: Some(mib << 20),
                ..ForkBudget::default()
            });
        }
        let free_before = free_mib();
        let call = format!("{hold_s}\n");
        let started = Instant::now();
        let (mut ids, mut stopped) = (vec![], "count");
        for _ in 0..forks {
            match session.fork(&source, ForkRequest::new(call.clone())) {
                Ok(id) => ids.push(id),
                Err(Error::ForkBudgetExceeded { .. }) => {
                    stopped = "budget";
                    break;
                }
                Err(e) if to_limit => {
                    eprintln!("hold: fork {} of {forks}: {e}", ids.len() + 1);
                    stopped = e.code().as_str();
                    break;
                }
                Err(e) => return Err(format!("fork {} of {forks}: {e}", ids.len() + 1)),
            }
        }
        let start_ms = started.elapsed().as_secs_f64() * 1000.0;
        // Halfway through the hold, every fork has started and none has ended.
        std::thread::sleep(Duration::from_millis(hold_s * 500).saturating_sub(started.elapsed()));
        let free_during = free_mib();
        let (mut answered, mut per_fork, mut sum) = (0u64, 0u64, 0u64);
        for id in &ids {
            match session
                .adopt(*id, call.as_bytes())
                .map_err(|e| e.to_string())?
            {
                Adoption::Matched(end) => {
                    if end.outcome.exit == GuestExit::Code(0) && end.outcome.stdout == b"held\n" {
                        answered += 1;
                    }
                    let peak = end.usage.peak_footprint.unwrap_or(0);
                    per_fork = per_fork.max(peak);
                    sum += peak;
                }
                Adoption::Missed(miss) => return Err(format!("a fork missed: {}", miss.as_str())),
            }
        }
        session.finish().map_err(|e| e.to_string())?;
        let held = ids.len() as u64;
        // A budget's refusal is right only under a budget; a fork that failed, only to the limit.
        let expected = match stopped {
            "count" => true,
            "budget" => budget_mib.is_some(),
            _ => to_limit,
        };
        let ok = answered == held && held > 0 && expected;
        Ok(format!(
            "{{\"held\": {held}, \"stopped\": \"{stopped}\", \"start_ms\": {start_ms:.3}, \"per_fork_mib\": {:.3}, \"forks_mib\": {:.3}, \"free_drop_mib\": {:.3}, \"load_1m\": {load}, \"ok\": {ok}}}",
            per_fork as f64 / MIB,
            sum as f64 / MIB,
            free_before - free_during
        ))
    }
}

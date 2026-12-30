//! One run of ampoule ADR 0070's measurement: how much of the memory a guest touched its world
//! still holds afterwards. Boots one sandbox session through `ampoule-vm` with the default policy's
//! memory (2048 MiB), and reads the runner's physical footprint (what macOS charges the world):
//! after boot (steady); right after a command that allocates and touches 1 GiB and exits, and
//! once it is back within 32 MiB of idle or 45 s passed, with the seconds that took; the same after
//! reading a 1 GiB file of the project (the guest's page cache). Also times both reads of the file,
//! so the cost of a dropped cache to the next read shows. Prints JSON, memory in MiB.
//! With `build PROJECT` after them, the world instead gets the Rust and gcc packs and a copy of
//! PROJECT (with its crates vendored), compiles its tests (`cargo test --no-run`, offline) and
//! reports the build's time, the footprint's peak during it (read every 250 ms), and the footprint
//! once back near idle or 120 s passed, with the seconds that took.
//! Usage: vm-memory RUNNER IMAGE_ROOTFS [build PROJECT]
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ampoule_sandbox::{GuestCommand, GuestExit};

fn footprint_mib(pid: i32) -> f64 {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V4,
            &mut info as *mut _ as *mut libc::rusage_info_t,
        )
    };
    assert_eq!(result, 0, "proc_pid_rusage of {pid}");
    info.ri_phys_footprint as f64 / (1024.0 * 1024.0)
}

/// Waits until the footprint is back within 32 MiB of `idle`, or `limit` seconds pass, reading it
/// every 500 ms. Returns the footprint then and the seconds it took (`limit` when it never came back).
fn returned(pid: i32, idle: f64, limit: f64) -> (f64, f64) {
    let started = Instant::now();
    loop {
        let now = footprint_mib(pid);
        let waited = started.elapsed().as_secs_f64();
        if now <= idle + 32.0 || waited >= limit {
            return (now, waited.min(limit));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The footprint once two readings 3 s apart differ by less than 4 MiB.
fn steady(pid: i32) -> f64 {
    let mut last = footprint_mib(pid);
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let now = footprint_mib(pid);
        if (now - last).abs() < 4.0 {
            return now;
        }
        last = now;
    }
}

fn runner_pid(runner: &str) -> i32 {
    let out = Command::new("pgrep").args(["-f", &format!("^{runner} ")]).output().expect("measurement step failed");
    let text = String::from_utf8(out.stdout).expect("measurement step failed");
    let pids: Vec<i32> = text.lines().map(|l| l.trim().parse().expect("measurement step failed")).collect();
    assert_eq!(pids.len(), 1, "one runner, found {pids:?}");
    pids[0]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (runner, image_source) = (&args[1], PathBuf::from(&args[2]));
    let build = (args.get(3).map(String::as_str) == Some("build")).then(|| PathBuf::from(&args[4]));
    let scratch = tempfile::tempdir().expect("measurement step failed");
    let scratch = scratch.path();
    let (home, project) = (scratch.join("home"), scratch.join("project"));
    for dir in [&home, &project] {
        std::fs::create_dir_all(dir).expect("measurement step failed");
    }
    if let Some(source) = &build {
        std::fs::remove_dir(&project).expect("measurement step failed");
        assert!(Command::new("cp").args(["-c", "-R"]).arg(source).arg(&project).status().expect("measurement step failed").success());
        let store = PathBuf::from(std::env::var("HOME").expect("measurement step failed")).join(".chrysopoet/ampoule/toolchains");
        let into = home.join(".chrysopoet/ampoule");
        std::fs::create_dir_all(&into).expect("measurement step failed");
        assert!(Command::new("cp").args(["-c", "-R", "-p"]).arg(&store).arg(into.join("toolchains")).status().expect("measurement step failed").success());
    } else
    // A 1 GiB file of random-looking bytes, so nothing on the way can compress it.
    {
        use std::io::Write;
        let mut file = std::fs::File::create(project.join("big")).expect("measurement step failed");
        let mut block = vec![0u8; 1 << 20];
        let mut x: u64 = 0x9E3779B97F4A7C15;
        for _ in 0..1024 {
            for chunk in block.chunks_mut(8) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                chunk.copy_from_slice(&x.to_le_bytes());
            }
            file.write_all(&block).expect("measurement step failed");
        }
    }
    let digest = image_source.parent().expect("measurement step failed").file_name().expect("measurement step failed").to_string_lossy().into_owned();
    let image = home.join(".chrysopoet/ampoule/images").join(&digest).join("rootfs");
    std::fs::create_dir_all(image.parent().expect("measurement step failed")).expect("measurement step failed");
    assert!(Command::new("cp").args(["-c", "-R", "-p"]).arg(&image_source).arg(&image).status().expect("measurement step failed").success());
    let locations = ampoule_data::Locations::at(home.clone(), home.clone());
    locations.locate_or_create_workspace(&project).expect("measurement step failed");
    let secrets = ampoule_vm::Secrets::new(locations, Arc::new(ampoule_testkit::FakeSecretStore::default()));
    let vm = ampoule_vm::Vm::new(secrets, Path::new(runner).to_path_buf(), Arc::default());
    let file = ampoule_policy::PolicyFile {
        image_digest: Some(digest),
        toolchains: if build.is_some() { vec!["rust@1.100.1".into(), "gcc@16.2.0".into()] } else { vec![] },
        ..ampoule_policy::default_file(std::env::consts::ARCH, 4).expect("measurement step failed")
    };
    let memory = file.memory_mib;
    let prepared = vm.prepare(&project, file, &ampoule_policy::Source::Default, &|_| {}).expect("measurement step failed");
    let mut session = vm.open(prepared).expect("measurement step failed");
    let mut exec = |argv: &[&str]| -> f64 {
        let started = Instant::now();
        let outcome = session.session().exec(GuestCommand::new(argv.iter().copied())).expect("measurement step failed");
        assert_eq!(outcome.exit, GuestExit::Code(0), "{argv:?}: {}", String::from_utf8_lossy(&outcome.stderr));
        started.elapsed().as_secs_f64() * 1000.0
    };
    exec(&["true"]);
    let pid = runner_pid(runner);
    let idle = steady(pid);
    if build.is_some() {
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sampler = {
            let done = done.clone();
            std::thread::spawn(move || {
                let mut peak: f64 = 0.0;
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    peak = peak.max(footprint_mib(pid));
                    std::thread::sleep(Duration::from_millis(250));
                }
                peak
            })
        };
        let build_ms = exec(&["sh", "-c", "cd /work && cargo test --workspace --offline --locked --no-run -q"]);
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        let peak = sampler.join().expect("measurement step failed").max(footprint_mib(pid));
        let end = footprint_mib(pid);
        let (after, back) = returned(pid, idle, 120.0);
        session.finish().expect("measurement step failed");
        println!(
            "{{\"guest_memory_mib\": {memory}, \"idle_mib\": {idle:.1}, \"build_ms\": {build_ms:.0}, \"build_peak_mib\": {peak:.1}, \"build_end_mib\": {end:.1}, \"build_after_mib\": {after:.1}, \"build_return_s\": {back:.1}}}"
        );
        return;
    }
    exec(&["dd", "if=/dev/zero", "of=/dev/null", "bs=1024M", "count=1"]);
    let alloc_now = footprint_mib(pid);
    let (alloc_after, alloc_return) = returned(pid, idle, 45.0);
    let read_ms = exec(&["sh", "-c", "cat /work/big > /dev/null"]);
    let cache_now = footprint_mib(pid);
    let (cache_after, cache_return) = returned(pid, idle, 45.0);
    let read_again_ms = exec(&["sh", "-c", "cat /work/big > /dev/null"]);
    session.finish().expect("measurement step failed");
    println!(
        "{{\"guest_memory_mib\": {memory}, \"idle_mib\": {idle:.1}, \"alloc_now_mib\": {alloc_now:.1}, \"alloc_after_mib\": {alloc_after:.1}, \"alloc_return_s\": {alloc_return:.1}, \"cache_now_mib\": {cache_now:.1}, \"cache_after_mib\": {cache_after:.1}, \"cache_return_s\": {cache_return:.1}, \"read_ms\": {read_ms:.1}, \"read_again_ms\": {read_again_ms:.1}}}"
    );
}

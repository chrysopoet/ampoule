//! The native sandbox on Linux, for real: these tests run wherever Linux has
//! Landlock ABI 6, such as the container of the cross-system check. The program is the crate's
//! `probe` example, which reports what it may do.
#![cfg(target_os = "linux")]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use poet_proc::{Service, ServiceState};
use poet_proc_process::System;
use poet_sandbox::{Confiner, ErrorCode, NativeFile, NativeRequest};
use poet_sandbox_landlock::{gpu_devices, Landlock};

/// The folder the examples are built in: `examples` beside the helper binary.
fn examples() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_poet-sandbox-confine")).with_file_name("examples")
}

fn landlock(runs: &Path) -> Landlock {
    Landlock::new(
        Box::<System>::default(),
        env!("CARGO_BIN_EXE_poet-sandbox-confine"),
        runs,
        runs.with_file_name("sockets"),
    )
}

fn request(dir: &Path, probes: &[String]) -> NativeRequest {
    std::fs::write(dir.join("model"), "words").unwrap();
    NativeRequest {
        folder: examples(),
        program: PathBuf::from("probe"),
        args: probes.to_vec(),
        files: vec![NativeFile {
            name: "model".into(),
            host: dir.join("model"),
        }],
        read_only: vec![],
        listen: false,
        gpu: false,
        socket: None,
        stderr: None,
    }
}

fn report(service: &mut Box<dyn Service>) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let tail = String::from_utf8_lossy(&service.tail().unwrap()).into_owned();
        if tail.contains("done") {
            return tail;
        }
        assert!(Instant::now() < until, "the program did not report: {tail}");
        assert_eq!(service.state().unwrap(), ServiceState::Running, "{tail}");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_program_reads_its_files_writes_its_home_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("secret");
    std::fs::write(&secret, "secret").unwrap();
    let probes: Vec<String> = [
        "read:{files}/model".to_string(),
        format!("read:{}", secret.display()),
        "write:/tmp/poet-sandbox-landlock-wrote".to_string(),
        "read:/proc/1/environ".to_string(),
        "list:/root".to_string(),
        "read:/etc/hostname".to_string(),
    ]
    .to_vec();
    let mut request = request(dir.path(), &probes);
    request.args.push("write:{files}/../home/note".into());
    let mut service = landlock(&dir.path().join("runs"))
        .start(&request)
        .unwrap()
        .service;
    let report = report(&mut service);
    assert!(
        report.lines().any(|l| l.ends_with("/files/model: allowed")),
        "{report}"
    );
    assert!(
        report.contains(&format!("read:{}: denied", secret.display())),
        "{report}"
    );
    assert!(
        report.contains("write:/tmp/poet-sandbox-landlock-wrote: denied"),
        "{report}"
    );
    assert!(report.contains("read:/proc/1/environ: denied"), "{report}");
    assert!(report.contains("list:/root: denied"), "{report}");
    assert!(report.contains("read:/etc/hostname: allowed"), "{report}");
    assert!(
        report.lines().any(|l| l.ends_with("/home/note: allowed")),
        "{report}"
    );
    service.stop().unwrap();
    assert!(
        !dir.path().join("runs").read_dir().unwrap().any(|_| true),
        "the run's folder stayed"
    );
}

#[test]
fn tcp_out_and_udp_are_refused_and_only_a_listening_program_listens() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = listener.local_addr().unwrap().port();
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let probes = vec![
        format!("connect:{open}"),
        "udp".to_string(),
        format!("listen:{free}"),
    ];
    let runs = dir.path().join("runs");
    let mut quiet = landlock(&runs)
        .start(&request(dir.path(), &probes))
        .unwrap()
        .service;
    let seen = report(&mut quiet);
    assert!(seen.contains(&format!("connect:{open}: denied")), "{seen}");
    assert!(seen.contains("udp: denied"), "{seen}");
    assert!(seen.contains(&format!("listen:{free}: denied")), "{seen}");
    quiet.stop().unwrap();

    let mut listening = request(dir.path(), &probes);
    listening.listen = true;
    let mut service = landlock(&runs).start(&listening).unwrap().service;
    let report = report(&mut service);
    assert!(
        report.contains(&format!("listen:{free}: allowed")),
        "{report}"
    );
    assert!(
        report.contains(&format!("connect:{open}: denied")),
        "{report}"
    );
    assert!(report.contains("udp: denied"), "{report}");
}

#[test]
fn a_helper_that_cannot_have_the_landlock_it_needs_refuses_to_run() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = landlock(&dir.path().join("runs"))
        .with_required_abi(99)
        .start(&request(dir.path(), &["read:{files}/model".to_string()]))
        .unwrap()
        .service;
    let until = Instant::now() + Duration::from_secs(10);
    let code = loop {
        if let ServiceState::Exited(code) = service.state().unwrap() {
            break code;
        }
        assert!(Instant::now() < until, "the helper ran");
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(code, Some(125));
    let tail = String::from_utf8_lossy(&service.tail().unwrap()).into_owned();
    assert!(!tail.contains("done"), "the program ran: {tail}");
}

#[test]
fn a_request_that_breaks_a_rule_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut bad = request(dir.path(), &[]);
    bad.program = PathBuf::from("../probe");
    match landlock(&dir.path().join("runs")).start(&bad) {
        Err(error) => assert_eq!(error.code(), ErrorCode::PolicyInvalid),
        Ok(_) => panic!("started"),
    }
}

#[test]
fn a_program_named_with_a_leading_dot_slash_runs_confined() {
    let dir = tempfile::tempdir().unwrap();
    let mut dotted = request(dir.path(), &["read:/etc/hostname".to_string()]);
    dotted.program = PathBuf::from("./probe");
    let mut service = landlock(&dir.path().join("runs"))
        .start(&dotted)
        .unwrap()
        .service;
    let report = report(&mut service);
    assert!(report.contains("read:/etc/hostname: allowed"), "{report}");
    service.stop().unwrap();
}

/// The probe's own test of a device, run here, unconfined.
#[path = "support/probe.rs"]
#[allow(dead_code)]
mod probe;

/// Without `gpu` a program opens none of the GPU's devices, and with it each that this process can
/// open unconfined. A machine with none (such as the container) is covered by the unit test of the
/// grants.
#[test]
fn the_gpu_devices_open_only_with_the_gpu() {
    let devices: Vec<String> = gpu_devices()
        .into_iter()
        .filter(|device| probe::device(device))
        .collect();
    if devices.is_empty() {
        eprintln!("no GPU device opens on this machine; the grants are checked by the unit test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let probes: Vec<String> = devices.iter().map(|d| format!("device:{d}")).collect();
    let runs = dir.path().join("runs");
    for gpu in [false, true] {
        let mut request = request(dir.path(), &probes);
        request.gpu = gpu;
        let mut service = landlock(&runs).start(&request).unwrap().service;
        let seen = report(&mut service);
        let expected = if gpu { "allowed" } else { "denied" };
        for device in &devices {
            assert!(
                seen.contains(&format!("device:{device}: {expected}")),
                "gpu {gpu}: {seen}"
            );
        }
        service.stop().unwrap();
    }
}

/// Landlock against the contract every `Confiner` passes.
struct Real(tempfile::TempDir);

impl poet_sandbox_testkit::native::Subject for Real {
    fn confiner(&self) -> Box<dyn Confiner> {
        Box::new(landlock(&self.0.path().join("runs")))
    }
    fn request(&self, dir: &Path) -> NativeRequest {
        poet_sandbox_testkit::native::sleeping_program(dir)
    }
    fn serving(&self, dir: &Path) -> Option<NativeRequest> {
        let mut serving = request(dir, &["serve:{socket}".to_string()]);
        serving.socket = Some("contract.sock".into());
        Some(serving)
    }
}

#[test]
fn a_socket_is_made_in_the_runs_folder_only_with_a_socket_and_the_runs_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs");
    let probes = vec!["unix:made.sock".to_string()];
    let mut without = landlock(&runs)
        .start(&request(dir.path(), &probes))
        .unwrap()
        .service;
    let seen = report(&mut without);
    assert!(seen.contains("unix:made.sock: denied"), "{seen}");
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&runs), 0o700);
    let run = runs.read_dir().unwrap().next().unwrap().unwrap().path();
    assert_eq!(mode(&run), 0o700);
    without.stop().unwrap();

    let mut with = request(dir.path(), &probes);
    with.socket = Some("served.sock".into());
    let mut service = landlock(&runs).start(&with).unwrap().service;
    let seen = report(&mut service);
    assert!(seen.contains("unix:made.sock: allowed"), "{seen}");
    assert_eq!(mode(&dir.path().join("sockets")), 0o700);
}

poet_sandbox_testkit::native_contract!(Real(tempfile::tempdir().unwrap()));

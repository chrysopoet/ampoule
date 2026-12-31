//! The native sandbox on this Mac. These tests make helpers, sign them, and leave their
//! containers for good (at most four for each profile of the `test` pool), so they are ignored by
//! default:
//!
//! ```sh
//! cargo test -p poet-sandbox-appsandbox --test confinement -- --ignored --test-threads 1
//! ```
#![cfg(target_os = "macos")]

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use poet_proc::{Service, ServiceState};
use poet_proc_process::System;
use poet_sandbox::{Confiner, Error, ErrorCode, NativeFile, NativeRequest, PolicyProblem};
use poet_sandbox_appsandbox::{with_identifier, AppSandbox, PLACEHOLDER_IDENTIFIER};

fn real_home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME"))
}

/// A sandbox of the `test` pool, with its helpers in a folder that stays across the tests, so a slot
/// made once is reused.
fn sandbox() -> AppSandbox {
    AppSandbox::new(
        Box::<System>::default(),
        env!("CARGO_BIN_EXE_poet-sandbox-cell"),
        std::env::temp_dir().join("poet-sandbox-appsandbox-test-cells"),
        real_home(),
        std::env::temp_dir().join("poet-sandbox-appsandbox-test-sockets"),
    )
    .with_pool_name("test")
}

/// A program that is a shell script: it reports what it may do on its standard error, then waits.
fn program(dir: &Path, script: &str) -> NativeRequest {
    let folder = dir.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("probe"),
        format!("#!/bin/sh\n{script}\necho done >&2\nexec sleep 30\n"),
    )
    .unwrap();
    let chmod = Command::new("chmod")
        .arg("755")
        .arg(folder.join("probe"))
        .status()
        .unwrap();
    assert!(chmod.success());
    std::fs::write(dir.join("model.txt"), "the model's words").unwrap();
    NativeRequest {
        folder,
        program: PathBuf::from("probe"),
        args: vec!["{files}".into(), real_home().display().to_string()],
        files: vec![NativeFile {
            name: "model.txt".into(),
            host: dir.join("model.txt"),
        }],
        read_only: vec![],
        listen: false,
        gpu: false,
        socket: None,
        stderr: None,
    }
}

/// The program's standard error once it has written `done`.
fn report(service: &mut Box<dyn Service>) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let tail = String::from_utf8_lossy(&service.tail().unwrap()).into_owned();
        if tail.contains("done") {
            return tail;
        }
        assert!(Instant::now() < until, "the program did not report: {tail}");
        assert_eq!(service.state().unwrap(), ServiceState::Running, "{tail}");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn a_program_reads_its_files_and_nothing_else_and_cannot_connect_out() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    std::fs::write(&outside, "secret").unwrap();
    let script = format!(
        r#"cat "$1/model.txt" >&2; echo >&2
ls "$2" >/dev/null 2>&1 && echo "home: allowed" >&2 || echo "home: denied" >&2
cat {outside} >/dev/null 2>&1 && echo "outside: allowed" >&2 || echo "outside: denied" >&2
touch /tmp/poet-sandbox-native-wrote 2>/dev/null && echo "tmp: allowed" >&2 || echo "tmp: denied" >&2
touch "$1/written" && echo "files: allowed" >&2 || echo "files: denied" >&2
/bin/sh -c 'nc -z -w 3 1.1.1.1 80' >/dev/null 2>&1 && echo "connect: allowed" >&2 || echo "connect: denied" >&2"#,
        outside = outside.display()
    );
    let mut service = sandbox()
        .start(&program(dir.path(), &script))
        .unwrap()
        .service;
    let report = report(&mut service);
    assert!(report.contains("the model's words"), "{report}");
    for line in [
        "home: denied",
        "outside: denied",
        "tmp: denied",
        "files: allowed",
        "connect: denied",
    ] {
        assert!(report.contains(line), "{line} in {report}");
    }
    let stopped = service.stop().unwrap();
    assert!(
        stopped.group_peak_footprint.is_some_and(|bytes| bytes > 0),
        "{stopped:?}"
    );
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn a_read_only_folder_is_readable_and_not_writable() {
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("library");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("module.py"), "print(1)").unwrap();
    let script = format!(
        r#"cat {lib}/module.py >/dev/null 2>&1 && echo "read: allowed" >&2 || echo "read: denied" >&2
touch {lib}/new 2>/dev/null && echo "write: allowed" >&2 || echo "write: denied" >&2"#,
        lib = library.display()
    );
    let mut request = program(dir.path(), &script);
    request.read_only = vec![library];
    let mut service = sandbox().start(&request).unwrap().service;
    let report = report(&mut service);
    assert!(report.contains("read: allowed"), "{report}");
    assert!(report.contains("write: denied"), "{report}");
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn a_program_that_listens_on_the_loopback_may_and_one_that_does_not_cannot() {
    let dir = tempfile::tempdir().unwrap();
    let port = 47_000 + (std::process::id() % 1000) as u16;
    let script = format!("echo listening >&2; echo done >&2; exec /usr/bin/nc -l 127.0.0.1 {port}");
    let mut listening = program(dir.path(), &script);
    listening.listen = true;
    let mut service = sandbox().start(&listening).unwrap().service;
    report(&mut service);
    let until = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            Instant::now() < until,
            "the listening program did not listen"
        );
        thread::sleep(Duration::from_millis(50));
    }
    service.stop().unwrap();

    let quiet = dir.path().join("quiet");
    let mut silent = program(
        &quiet,
        &format!("/usr/bin/nc -l 127.0.0.1 {} 2>&1 >&2 &\nsleep 1", port + 1),
    );
    silent.listen = false;
    let mut service = sandbox().start(&silent).unwrap().service;
    report(&mut service);
    assert!(
        TcpStream::connect(("127.0.0.1", port + 1)).is_err(),
        "a program without listen listened"
    );
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn programs_of_different_profiles_share_containers_and_never_at_once() {
    // A container is taken from the pool's free list by any profile, and is
    // different for programs running at once. Each run starts empty.
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("library");
    std::fs::create_dir_all(&library).unwrap();
    let script =
        r#"pwd >&2; ls "$(pwd)" | tr '\n' ' ' >&2; echo >&2; touch "$(pwd)/left-by-a-run""#;
    let plain = program(dir.path(), script);
    let mut granted = program(dir.path(), script);
    granted.read_only = vec![library];
    let sandbox = sandbox();
    let mut one = sandbox.start(&plain).unwrap().service;
    let mut two = sandbox.start(&granted).unwrap().service;
    let first = report(&mut one);
    let second = report(&mut two);
    let container_of = |report: &str| {
        report
            .lines()
            .find(|line| line.contains("/Library/Containers/"))
            .unwrap()
            .to_string()
    };
    assert_ne!(
        container_of(&first),
        container_of(&second),
        "two programs at once must not share a container"
    );
    one.stop().unwrap();
    two.stop().unwrap();
    // The next program takes an idle container, which starts empty.
    let mut again = sandbox.start(&granted).unwrap().service;
    let third = report(&mut again);
    assert!(
        third.contains(&container_of(&first)) || third.contains(&container_of(&second)),
        "a program after both stopped reuses one of the pool's containers: {third}"
    );
    assert!(
        !third.contains("left-by-a-run"),
        "a run saw the one before it: {third}"
    );
    again.stop().unwrap();
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn four_programs_of_four_profiles_at_once_each_have_a_container() {
    // Concurrent programs never share a container, and each profile's helper runs in
    // whichever container the free list gives it.
    let dir = tempfile::tempdir().unwrap();
    let script = r#"pwd >&2; echo >&2"#;
    let mut services = Vec::new();
    for i in 0..4 {
        let library = dir.path().join(format!("library-{i}"));
        std::fs::create_dir_all(&library).unwrap();
        let mut request = program(dir.path(), script);
        request.read_only = vec![library];
        services.push(sandbox().start(&request).unwrap().service);
    }
    let containers: std::collections::BTreeSet<String> = services
        .iter_mut()
        .map(|service| {
            report(service)
                .lines()
                .find(|line| line.contains("/Library/Containers/"))
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(containers.len(), 4, "{containers:?}");
    for mut service in services {
        service.stop().unwrap();
    }
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn many_programs_of_many_profiles_start_and_stop_together_and_share_the_pools_containers() {
    // Eight programs of four profiles start together on eight threads, each with a sandbox of its
    // own as separate callers have, then stop together, three times over. The free list's lock is
    // the only thing they share.
    const PROGRAMS: usize = 8;
    const PROFILES: usize = 4;
    const ROUNDS: usize = 3;
    let dir = tempfile::tempdir().unwrap();
    let script =
        r#"pwd >&2; ls "$(pwd)" | tr '\n' ' ' >&2; echo >&2; touch "$(pwd)/left-by-a-run""#;
    // Profile 0 is the plain program; each other profile reads a folder of its own, so its
    // entitlements, and its helper, differ.
    let requests: Vec<NativeRequest> = (0..PROFILES)
        .map(|p| {
            let mut request = program(dir.path(), script);
            if p > 0 {
                let library = dir.path().join(format!("library-{p}"));
                std::fs::create_dir_all(&library).unwrap();
                request.read_only = vec![library];
            }
            request
        })
        .collect();
    let container_of = |report: &str| {
        report
            .lines()
            .find(|line| line.contains("/Library/Containers/"))
            .unwrap_or_else(|| panic!("no container in {report}"))
            .to_string()
    };
    let barrier = std::sync::Barrier::new(PROGRAMS);
    let mut used = std::collections::BTreeSet::new();
    for round in 0..ROUNDS {
        let reports: Vec<String> = thread::scope(|scope| {
            let runs: Vec<_> = (0..PROGRAMS)
                .map(|i| {
                    let (request, barrier) = (&requests[i % PROFILES], &barrier);
                    scope.spawn(move || {
                        barrier.wait();
                        let mut service = sandbox().start(request).unwrap().service;
                        let said = report(&mut service);
                        // Every program runs before any stops, so all eight hold a container.
                        barrier.wait();
                        service.stop().unwrap();
                        said
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        let containers: std::collections::BTreeSet<String> =
            reports.iter().map(|r| container_of(r)).collect();
        assert_eq!(
            containers.len(),
            PROGRAMS,
            "round {round}: programs at once must not share a container: {containers:?}"
        );
        for said in &reports {
            assert!(
                !said.contains("left-by-a-run"),
                "round {round}: a run saw the one before it: {said}"
            );
        }
        used.extend(containers);
    }
    assert_eq!(
        used.len(),
        PROGRAMS,
        "the pool grows only with the programs running at once: {used:?}"
    );
    // With all stopped, each profile in turn takes the lowest idle container: one container serves
    // every profile.
    let serial: std::collections::BTreeSet<String> = requests
        .iter()
        .map(|request| {
            let mut service = sandbox().start(request).unwrap().service;
            let said = report(&mut service);
            service.stop().unwrap();
            assert!(!said.contains("left-by-a-run"), "{said}");
            container_of(&said)
        })
        .collect();
    assert_eq!(serial.len(), 1, "{serial:?}");
}

#[test]
#[ignore = "signs a helper without the App Sandbox"]
fn a_helper_without_the_app_sandbox_refuses_to_run() {
    let dir = tempfile::tempdir().unwrap();
    let built = std::fs::read(env!("CARGO_BIN_EXE_poet-sandbox-cell")).unwrap();
    let helper = dir.path().join("poet-sandbox-cell");
    std::fs::write(
        &helper,
        with_identifier(&built, "org.chrysopoet.sandbox.cell.ffffffff.000000ff").unwrap(),
    )
    .unwrap();
    assert!(Command::new("chmod")
        .arg("755")
        .arg(&helper)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("codesign")
        .args(["-s", "-", "-f"])
        .arg(&helper)
        .status()
        .unwrap()
        .success());
    let status = Command::new(&helper)
        .arg("--denied")
        .arg(real_home())
        .args(["--", "/usr/bin/true"])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(125));
}

#[test]
fn the_built_helper_holds_its_placeholder_once() {
    let built = std::fs::read(env!("CARGO_BIN_EXE_poet-sandbox-cell")).unwrap();
    assert!(with_identifier(
        &built,
        &PLACEHOLDER_IDENTIFIER.replace("00000000", "12345678")
    )
    .is_ok());
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn a_program_that_runs_in_place_cannot_write_its_folder_and_the_folder_stays() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"own="$(dirname "$0")"
cat "$0" >/dev/null 2>&1 && echo "own file: readable" >&2 || echo "own file: denied" >&2
touch "$own/written" 2>/dev/null && echo "own folder: allowed" >&2 || echo "own folder: denied" >&2"#;
    let request = program(dir.path(), script);
    let folder = request.folder.clone();
    let mut service = sandbox().start(&request).unwrap().service;
    let report = report(&mut service);
    assert!(report.contains("own file: readable"), "{report}");
    assert!(report.contains("own folder: denied"), "{report}");
    service.stop().unwrap();
    assert!(
        folder.join("probe").is_file(),
        "the caller's folder was removed"
    );
    assert!(!folder.join("written").exists());
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn a_file_is_read_in_place_never_written_and_stays_after_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"cat "$1/model.txt" >&2; echo >&2
echo changed 2>/dev/null > "$1/model.txt" && echo "write through: allowed" >&2 || echo "write through: denied" >&2
rm -f "$1/model.txt" 2>/dev/null; echo "removed the link" >&2"#;
    let request = program(dir.path(), script);
    let mut service = sandbox().start(&request).unwrap().service;
    let report = report(&mut service);
    assert!(report.contains("the model's words"), "{report}");
    assert!(report.contains("write through: denied"), "{report}");
    service.stop().unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("model.txt")).unwrap(),
        "the model's words",
        "the caller's file must survive the run and the emptied container"
    );
}

#[test]
fn a_folder_another_user_can_write_is_refused_before_any_helper_is_made() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let request = program(dir.path(), "true");
    std::fs::set_permissions(&request.folder, std::fs::Permissions::from_mode(0o775)).unwrap();
    let error = match sandbox().start(&request) {
        Err(error) => error,
        Ok(_) => panic!("a folder the group can write started"),
    };
    assert!(
        matches!(
            error,
            Error::PolicyInvalid(PolicyProblem::NativeNotPrivate(_))
        ),
        "{error:?}"
    );
}

#[test]
fn a_request_that_breaks_a_rule_is_refused_before_any_helper_is_made() {
    let dir = tempfile::tempdir().unwrap();
    let mut request = program(dir.path(), "true");
    request.program = PathBuf::from("../escape");
    let error = match sandbox().start(&request) {
        Err(error) => error,
        Ok(_) => panic!("a bad request started"),
    };
    assert_eq!(error.code(), ErrorCode::PolicyInvalid);
}

/// The App Sandbox against the contract every `Confiner` passes.
struct Real;

impl poet_sandbox_testkit::native::Subject for Real {
    fn confiner(&self) -> Box<dyn Confiner> {
        Box::new(sandbox())
    }
    fn request(&self, dir: &Path) -> NativeRequest {
        poet_sandbox_testkit::native::sleeping_program(dir)
    }
    /// A script that serves on its socket with `nc`, which writes what the script pipes into it.
    fn serving(&self, dir: &Path) -> Option<NativeRequest> {
        let mut request = program(dir, r#"printf 'served\n' | /usr/bin/nc -lU "$3" &"#);
        request.socket = Some("contract.sock".into());
        request.args.push("{socket}".into());
        Some(request)
    }
}

#[test]
#[ignore = "makes and signs App Sandbox helpers, whose containers stay"]
fn a_socket_outside_the_container_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let outside =
        std::env::temp_dir().join(format!("poet-sandbox-outside-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&outside);
    let script = format!("/usr/bin/nc -lU {} 2>&1 >&2 &\nsleep 1", outside.display());
    let mut run = sandbox()
        .start(&program(dir.path(), &script))
        .unwrap()
        .service;
    report(&mut run);
    assert!(
        std::fs::symlink_metadata(&outside).is_err(),
        "a program made a socket outside its container"
    );
}

poet_sandbox_testkit::native_contract!(Real, #[ignore = "makes and signs App Sandbox helpers, whose containers stay"]);

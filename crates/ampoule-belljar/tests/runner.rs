//! The runner as a program of its own: each way it ends before it answers has its own code, and
//! its loop answers the host's requests.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use ampoule_belljar::protocol::{Answer, End, GrantArg, RunnerArgs, ANSWER_LIMIT, PROTOCOL};
use ampoule_belljar::BelljarMachine;
use ampoule_sandbox::{Error, ErrorCode, Machine, World};
use ampoule_wire::{read_frame, write_request, Request, RunRequest};
use sequester::NotStarted;
use sequester_process::System;

fn script(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("runner");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn world(root: &Path) -> World {
    World {
        image: root.to_path_buf(),
        image_digest: "0".repeat(64),
        grants: vec![],
        memory_mib: 512,
        cpus: 2,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
        disks: vec![],
    }
}

fn boot_with(body: &str) -> Error {
    let dir = tempfile::tempdir().unwrap();
    let runner = script(dir.path(), body);
    let machine = BelljarMachine::new(Box::<System>::default(), runner)
        .with_socket_folder(dir.path())
        .with_boot_timeout(Duration::from_secs(10));
    match machine.boot(&world(dir.path())) {
        Err(error) => error,
        Ok(_) => panic!("a runner that never answers booted"),
    }
}

#[test]
fn each_way_a_runner_ends_before_it_answers_has_its_own_code() {
    let error = boot_with("echo 'unknown argument --x' >&2; exit 2");
    assert_eq!(error.code(), ErrorCode::RunnerRefused, "{error}");
    assert!(
        matches!(error, Error::RunnerRefused { code: 2, ref output } if output.contains("--x"))
    );

    let error = boot_with("exit 3");
    assert_eq!(error.code(), ErrorCode::SandboxUnsupported, "{error}");

    let error = boot_with("echo 7 >&2; exit 5");
    assert!(
        matches!(
            error,
            Error::RunnerMismatch {
                sent: PROTOCOL,
                found: 7
            }
        ),
        "{error}"
    );

    // An exit 5 without a number is not a stated cause, and neither is any other exit.
    let error = boot_with("echo confused >&2; exit 5");
    assert_eq!(error.code(), ErrorCode::GuestLost, "{error}");
    let error = boot_with("echo broke >&2; exit 4");
    assert_eq!(error.code(), ErrorCode::GuestLost, "{error}");
    assert!(error.to_string().contains("broke"), "{error}");
}

#[test]
fn the_runner_refuses_another_protocol_and_a_wrong_line_by_its_exit_code() {
    let runner = env!("CARGO_BIN_EXE_ampoule-belljar-runner");
    let other = Command::new(runner)
        .args(["--protocol", "999", "--new-flag"])
        .output()
        .unwrap();
    assert_eq!(other.status.code(), Some(5));
    assert_eq!(
        String::from_utf8_lossy(&other.stderr).trim(),
        PROTOCOL.to_string()
    );

    let wrong = Command::new(runner)
        .args(["--protocol", &PROTOCOL.to_string(), "--socket", "s"])
        .output()
        .unwrap();
    assert_eq!(wrong.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("--scratch"));

    let help = Command::new(runner).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--protocol"));
}

/// A platform that runs nothing: it answers each world with the status and output it is given, or
/// waits for the world's cancel. `cat PATH` answers with the file's bytes in the world's image, and
/// `image` with the image's file name.
struct FakePlatform;

fn outcome(status: i32, output: Vec<u8>) -> belljar::Outcome {
    belljar::Outcome {
        status,
        output,
        exits: 0,
        reads: belljar::ReadSummary::default(),
        elapsed_ticks: 0,
        frequency_hz: 1,
        spills: 0,
        spilled_bytes: 0,
        counts: None,
    }
}

impl belljar::Platform for FakePlatform {
    fn run(&mut self, world: &belljar::World) -> Result<belljar::Outcome, belljar::Error> {
        // The command's own words follow `sh -c LINE sh`.
        let words = &world.args[4..];
        if words.first().map(Vec::as_slice) == Some(b"sleep") {
            let cancel = world.cancel.clone().expect("a run can be cancelled");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !cancel.is_cancelled() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Err(belljar::Error::Cancelled);
        }
        let image = world.image.as_ref().expect("a world has its image");
        match words.first().map(Vec::as_slice) {
            Some(b"cat") => {
                let mapped = carboy_fs::MappedImage::open(image).unwrap();
                let image = mapped.image();
                let path = words[1].strip_prefix(b"/").unwrap_or(&words[1]);
                Ok(match image.find(path).unwrap() {
                    Some(entry) => outcome(0, image.content(&entry).unwrap().to_vec()),
                    None => outcome(1, vec![]),
                })
            }
            Some(b"image") => Ok(outcome(
                0,
                image.file_name().unwrap().as_encoded_bytes().to_vec(),
            )),
            _ => Ok(outcome(7, words.concat())),
        }
    }
}

fn ask(socket: &Path, request: &Request) -> Option<Answer> {
    let mut stream = UnixStream::connect(socket).unwrap();
    write_request(&mut stream, request).unwrap();
    read_frame(&mut stream, ANSWER_LIMIT)
        .unwrap()
        .map(|frame| Answer::decode(&frame).unwrap())
}

fn run(argv: &[&str]) -> Request {
    Request::Run(RunRequest {
        argv: argv.iter().map(|w| w.as_bytes().to_vec()).collect(),
        dir: None,
        env: vec![],
    })
}

fn executable(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "x").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn the_runner_answers_each_request_of_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let (root, vendor, scratch) = (
        dir.path().join("root"),
        dir.path().join("vendor"),
        dir.path().join("s"),
    );
    executable(&root.join("bin/sh"));
    executable(&root.join("bin/echo"));
    executable(&root.join("bin/sleep"));
    fs::write(root.join("bin/plain"), "x").unwrap();
    fs::create_dir_all(&vendor).unwrap();
    fs::create_dir_all(&scratch).unwrap();
    let socket = dir.path().join("a.sock");
    let args = RunnerArgs {
        socket: socket.clone(),
        scratch,
        root: root.clone(),
        grants: vec![GrantArg {
            host: vendor,
            guest: "/vendor".into(),
            read_only: true,
        }],
    };
    std::thread::spawn(move || ampoule_belljar::runner::serve(args, &mut FakePlatform));
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "the runner never opened its socket"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ask(&socket, &Request::Ping), Some(Answer::Pong));
    assert_eq!(
        ask(&socket, &Request::Check),
        Some(Answer::Checked {
            build: ampoule_belljar::build(),
            mounts: vec![("/vendor".into(), true)],
        })
    );
    let ran = |end| {
        Some(Answer::Ran {
            end,
            stdout: vec![],
            stderr: vec![],
            truncated: false,
        })
    };
    assert_eq!(
        ask(&socket, &run(&["nothing"])),
        ran(End::NotStarted(NotStarted::NotFound))
    );
    assert_eq!(
        ask(&socket, &run(&["plain"])),
        ran(End::NotStarted(NotStarted::NotAllowed))
    );
    assert_eq!(
        ask(&socket, &run(&["echo", "hi"])),
        Some(Answer::Ran {
            end: End::Code(7),
            stdout: b"echohi".to_vec(),
            stderr: vec![],
            truncated: false,
        })
    );
    // A host that ends the connection cancels the run, and gets no answer; the next is answered.
    {
        let mut stream = UnixStream::connect(&socket).unwrap();
        write_request(&mut stream, &run(&["sleep", "30"])).unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(ask(&socket, &Request::Ping), Some(Answer::Pong));
    // A folder that is not there is not started in.
    let mut request = RunRequest {
        argv: vec![b"echo".to_vec()],
        dir: Some(b"/nowhere".to_vec()),
        env: vec![],
    };
    assert_eq!(
        ask(&socket, &Request::Run(request.clone())),
        ran(End::NotStarted(NotStarted::NotFound))
    );
    request.dir = None;
    fs::remove_file(root.join("bin/sh")).unwrap();
    // The shell went from the root, and the next command's image is refreshed from it.
    assert_eq!(ask(&socket, &Request::Run(request)), ran(End::NoShell));
}

/// Starts the runner over the fake platform on `root` with `grants`, and waits for its socket.
fn serve(dir: &Path, root: &Path, grants: Vec<GrantArg>) -> PathBuf {
    let scratch = dir.join("s");
    fs::create_dir_all(&scratch).unwrap();
    let socket = dir.join("a.sock");
    let args = RunnerArgs {
        socket: socket.clone(),
        scratch,
        root: root.to_path_buf(),
        grants,
    };
    std::thread::spawn(move || ampoule_belljar::runner::serve(args, &mut FakePlatform));
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "the runner never opened its socket"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    socket
}

fn stdout_of(answer: Option<Answer>) -> Vec<u8> {
    match answer {
        Some(Answer::Ran {
            end: End::Code(0),
            stdout,
            ..
        }) => stdout,
        other => panic!("the command did not run: {other:?}"),
    }
}

#[test]
fn each_command_sees_the_folders_as_the_host_has_them_when_it_starts() {
    let dir = tempfile::tempdir().unwrap();
    let (root, docs) = (dir.path().join("root"), dir.path().join("docs"));
    executable(&root.join("bin/sh"));
    executable(&root.join("bin/cat"));
    executable(&root.join("bin/image"));
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("notes.txt"), "first").unwrap();
    fs::write(root.join("etc.txt"), "root").unwrap();
    let socket = serve(
        dir.path(),
        &root,
        vec![GrantArg {
            host: docs.clone(),
            guest: "/docs".into(),
            read_only: true,
        }],
    );
    let image = || stdout_of(ask(&socket, &run(&["image"])));
    let cat = |path: &str| stdout_of(ask(&socket, &run(&["cat", path])));
    assert_eq!(cat("/docs/notes.txt"), b"first");
    let packed = image();

    // Nothing changed between two commands: the image stays, not packed again.
    assert_eq!(image(), packed);

    // The host edits a grant and the root between two commands: the next command sees both, in an
    // image refreshed from them. The edit keeps the file's size, so only its times show it.
    fs::write(docs.join("notes.txt"), "again").unwrap();
    fs::write(docs.join("new.txt"), "added").unwrap();
    fs::remove_file(root.join("etc.txt")).unwrap();
    assert_eq!(cat("/docs/notes.txt"), b"again");
    assert_ne!(image(), packed);
    assert_eq!(cat("/docs/new.txt"), b"added");
    assert!(matches!(
        ask(&socket, &run(&["cat", "/etc.txt"])),
        Some(Answer::Ran {
            end: End::Code(1),
            ..
        })
    ));
}

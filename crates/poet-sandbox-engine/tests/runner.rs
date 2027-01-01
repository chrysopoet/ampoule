//! The runner as a program of its own: each way it ends before it answers has its own code, and
//! its loop answers the host's requests.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use poet_proc::NotStarted;
use poet_proc_process::System;
use poet_sandbox::{ClonePriority, Error, ErrorCode, Machine, World};
use poet_sandbox_engine::protocol::{Answer, End, GrantArg, RunnerArgs, ANSWER_LIMIT, PROTOCOL};
use poet_sandbox_engine::BelljarMachine;
use poet_sandbox_wire::{read_frame, write_request, Request, RunRequest};

fn script(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("runner");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn world(root: &Path) -> World {
    World {
        root_image: None,
        image: root.to_path_buf(),
        image_digest: "0".repeat(64),
        grants: vec![],
        memory_mib: 512,
        cpus: 2,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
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
fn missing_runner_names_its_location_build_and_signing_steps() {
    let dir = tempfile::tempdir().unwrap();
    let runner = dir.path().join("poet-sandbox-vm-runner");
    let error = BelljarMachine::new(Box::<System>::default(), &runner)
        .with_socket_folder(dir.path())
        .boot(&world(dir.path()))
        .err()
        .expect("no runner in the empty directory");
    assert!(matches!(
        error,
        Error::SandboxUnavailable { ref source, .. }
            if source.kind() == std::io::ErrorKind::NotFound
    ));
    let message = error.to_string();
    assert!(message.contains(runner.to_str().unwrap()), "{message}");
    assert!(
        message.contains("cargo build --locked -p poet-sandbox-engine"),
        "{message}"
    );
    if cfg!(target_os = "macos") {
        assert!(
            message.contains("codesign -s - -f --entitlements"),
            "{message}"
        );
        assert!(message.contains("crates/poet-sandbox-engine/hypervisor.entitlements"));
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

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn runner_signature_diagnosis() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("image");
    fs::create_dir(&image).unwrap();
    let boot = |path: &Path| {
        BelljarMachine::new(Box::<System>::default(), path)
            .with_socket_folder(dir.path())
            .boot(&world(&image))
    };
    let unsigned = dir.path().join("runner");
    let missing = boot(&unsigned).err().expect("missing runner");
    assert!(
        matches!(missing, Error::SandboxUnavailable { ref source, .. }
        if source.kind() == std::io::ErrorKind::NotFound),
        "{missing}"
    );

    // Apple silicon needs an ad hoc signature even without entitlements.
    let signed = dir.path().join("signed");
    for path in [&unsigned, &signed] {
        fs::copy(env!("CARGO_BIN_EXE_poet-sandbox-vm-runner"), path).unwrap();
        let mut sign = Command::new("/usr/bin/codesign");
        sign.args(["-f", "-s", "-"]);
        if path == &signed {
            sign.arg("--entitlements")
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("hypervisor.entitlements"));
        }
        assert!(sign.arg(path).status().unwrap().success());
    }
    let denied = boot(&unsigned).err().expect("unentitled runner");
    assert_eq!(denied.code(), ErrorCode::SandboxUnavailable, "{denied}");
    assert!(
        denied.to_string().contains("com.apple.security.hypervisor"),
        "{denied}"
    );
    boot(&signed).unwrap();
}

#[test]
fn the_runner_refuses_another_protocol_and_a_wrong_line_by_its_exit_code() {
    let runner = env!("CARGO_BIN_EXE_poet-sandbox-vm-runner");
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
/// waits for the world's cancel, writing to the world's streams when it has them. `cat PATH`
/// answers with the file's bytes in the world's image, `image` with the image's file name, `both`
/// writes `out` and `err` apart, `env` writes its folder and environment, and `speak` writes
/// `first`, then waits for the cancel. It keeps `wait` (which writes `ready`) and refuses to keep
/// `threads`; any other command ends before it waits, with status 7. A clone writes `got:`, its
/// input and its image's file name, and ends with status 0.
struct FakePlatform;

/// Writes `bytes` to the world's descriptor `n`, or gives them back to keep when it has no streams.
fn emit(world: &poet_vm::World, n: u8, bytes: &[u8]) -> Vec<u8> {
    use std::io::Write;
    match world.streams.as_ref().and_then(|s| s.of(n)) {
        Some(stream) => {
            let fd = stream.as_fd().try_clone_to_owned().unwrap();
            fs::File::from(fd).write_all(bytes).unwrap();
            vec![]
        }
        None => bytes.to_vec(),
    }
}

/// Waits for the world's cancel, at most 10 seconds.
fn wait_for_cancel(world: &poet_vm::World) -> Result<poet_vm::Outcome, poet_vm::Error> {
    let cancel = world.cancel.clone().expect("a run can be cancelled");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cancel.is_cancelled() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    Err(poet_vm::Error::Cancelled)
}

fn outcome(status: i32, output: Vec<u8>) -> poet_vm::Outcome {
    poet_vm::Outcome {
        status,
        output,
        exits: 0,
        reads: poet_vm::ReadSummary::default(),
        elapsed_ticks: 0,
        frequency_hz: 1,
        spills: 0,
        spilled_bytes: 0,
        counts: None,
        peak_memory: 3 << 20,
    }
}

impl poet_vm::Platform for FakePlatform {
    fn snapshot(
        &mut self,
        world: &poet_vm::World,
        path: &Path,
    ) -> Result<poet_vm::Snapshot, poet_vm::Error> {
        assert!(world.layer.is_none(), "a kept world has no layer");
        assert!(
            world.streams.is_none(),
            "a kept command's standard error goes with its output"
        );
        match world.args.first().map(Vec::as_slice) {
            Some(b"wait") => {
                fs::write(path, b"state").unwrap();
                Ok(poet_vm::Snapshot {
                    path: path.to_path_buf(),
                    digest: [0xab; 32],
                    checked: poet_vm::Checked::from_words([42; 7]),
                    memory: 4 << 20,
                    output: b"ready\n".to_vec(),
                })
            }
            Some(b"threads") => Err(poet_vm::Error::SnapshotRefused {
                reason: "more than one thread",
            }),
            _ => Err(poet_vm::Error::NotPaused { status: 7 }),
        }
    }

    fn run(&mut self, world: &poet_vm::World) -> Result<poet_vm::Outcome, poet_vm::Error> {
        if let Some(state) = &world.clone_of {
            assert_eq!(world.checked, Some(poet_vm::Checked::from_words([42; 7])));
            assert_eq!(fs::read(state).unwrap(), b"state");
            let image = world.image.as_ref().expect("a clone has its image");
            let shared_refs: Vec<&Path> = world.shared.iter().map(PathBuf::as_path).collect();
            let mapped = poet_vm_layer::MappedImage::open_with(image, None, &shared_refs)
                .expect("clone image opens with its shared images");
            let _ = mapped.image();
            let mut output = b"got:".to_vec();
            output.extend_from_slice(&world.input);
            output.extend_from_slice(image.file_name().unwrap().as_encoded_bytes());
            output.extend_from_slice(format!(":{:?}", world.priority).as_bytes());
            if !world.shared.is_empty() {
                output.extend_from_slice(format!(":shared={}", world.shared.len()).as_bytes());
            }
            return Ok(outcome(0, output));
        }
        // The program is started at the path the runner found, with the command's own words.
        let words = &world.args;
        let name = words.first().expect("a command has its name");
        assert_eq!(
            world.program_at.as_deref(),
            Some([b"/bin/", name.as_slice()].concat().as_slice()),
            "the program is found in the path"
        );
        let image = world.image.as_ref().expect("a world has its image");
        let out = |bytes: &[u8]| emit(world, 1, bytes);
        match name.as_slice() {
            b"sleep" => wait_for_cancel(world),
            b"speak" => {
                out(b"first");
                wait_for_cancel(world)
            }
            b"term" => {
                // On a terminal: writes "ready", then "winch" at each window change, and ends with
                // 130 at an interrupt.
                let (tx, rx) = std::sync::mpsc::channel();
                let signals = world
                    .signals
                    .as_ref()
                    .expect("a terminal command takes signals");
                let _watch = signals.watch(move |s| {
                    let _ = tx.send(s);
                });
                out(b"ready");
                loop {
                    match rx.recv_timeout(Duration::from_secs(10)) {
                        Ok(poet_vm::TerminalSignal::WindowChanged) => {
                            out(b"winch");
                        }
                        Ok(poet_vm::TerminalSignal::Interrupt) => return Ok(outcome(130, vec![])),
                        Ok(_) | Err(_) => return Ok(outcome(1, vec![])),
                    }
                }
            }
            b"cat" => {
                let mapped = match &world.base {
                    Some(base) => poet_vm_layer::MappedImage::open_on(image, base).unwrap(),
                    None => poet_vm_layer::MappedImage::open(image).unwrap(),
                };
                let image = mapped.image();
                let path = words[1].strip_prefix(b"/").unwrap_or(&words[1]);
                Ok(match image.find(path).unwrap() {
                    Some(entry) => outcome(0, out(image.content(&entry).unwrap())),
                    None => outcome(1, vec![]),
                })
            }
            b"base" => Ok(outcome(
                0,
                out(world.base.as_ref().map_or(b"none".as_slice(), |base| {
                    base.file_name().unwrap().as_encoded_bytes()
                })),
            )),
            b"image" => Ok(outcome(
                0,
                out(image.file_name().unwrap().as_encoded_bytes()),
            )),
            b"limits" => {
                let text = format!("{:?} {:?} {:?}", world.memory, world.cpus, world.read_only);
                Ok(outcome(0, emit(world, 1, text.as_bytes())))
            }
            b"hog" => Err(poet_vm::Error::OutOfMemory { limit: 1 << 20 }),
            b"both" => {
                out(b"out");
                emit(world, 2, b"err");
                Ok(outcome(0, vec![]))
            }
            b"env" => {
                let mut text = world.dir.clone().unwrap_or_default();
                for entry in &world.env {
                    text.push(b' ');
                    text.extend_from_slice(entry);
                }
                Ok(outcome(0, out(&text)))
            }
            _ => Ok(outcome(7, out(&words.concat()))),
        }
    }
}

/// Asks the runner, and gives its answer, a run's output pieces put into its end's streams.
fn ask(socket: &Path, request: &Request) -> Option<Answer> {
    ask_with_peak(socket, request).0
}

/// [`ask`], and the world's peak memory the runner sent before the run's end.
fn ask_with_peak(socket: &Path, request: &Request) -> (Option<Answer>, Option<u64>) {
    let mut stream = UnixStream::connect(socket).unwrap();
    write_request(&mut stream, request).unwrap();
    let (mut out, mut err) = (vec![], vec![]);
    let mut peak = None;
    loop {
        let answer = read_frame(&mut stream, ANSWER_LIMIT)
            .unwrap()
            .map(|frame| Answer::decode(&frame).unwrap());
        match answer {
            Some(Answer::Output { stream, data }) => match stream {
                poet_sandbox::Stream::Stdout => out.extend(data),
                poet_sandbox::Stream::Stderr => err.extend(data),
            },
            Some(Answer::Peak { memory }) => peak = Some(memory),
            Some(Answer::Ran {
                end,
                stdout,
                stderr,
                truncated,
            }) => {
                out.extend(stdout);
                err.extend(stderr);
                let ran = Answer::Ran {
                    end,
                    stdout: out,
                    stderr: err,
                    truncated,
                };
                return (Some(ran), peak);
            }
            other => return (other, peak),
        }
    }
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
    for program in ["echo", "sleep", "both", "env", "speak", "limits", "hog"] {
        executable(&root.join("bin").join(program));
    }
    fs::write(root.join("bin/plain"), "x").unwrap();
    fs::create_dir_all(root.join("work")).unwrap();
    fs::create_dir_all(&vendor).unwrap();
    fs::create_dir_all(&scratch).unwrap();
    let socket = dir.path().join("a.sock");
    let args = RunnerArgs {
        socket: socket.clone(),
        scratch,
        root: root.clone(),
        root_image: None,
        grants: vec![GrantArg {
            host: vendor,
            guest: "/vendor".into(),
            read_only: true,
        }],
        disks: vec![],
        relay: None,
        proxy_port: 27631,
        ports: vec![],
        overlay: None,
        memory_mib: Some(512),
        cpus: Some(2),
        read_ahead: None,
    };
    std::thread::spawn(move || poet_sandbox_engine::runner::serve(args, &mut FakePlatform));
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "the runner never opened its socket"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ask(&socket, &Request::Ping), Some(Answer::Pong));
    // The world has the memory and the processors of the command line, and its read-only grant
    // takes no write; a world past its memory ends so.
    let limits = ask(&socket, &run(&["limits"]));
    let Some(Answer::Ran { stdout, .. }) = limits else {
        panic!("{limits:?}")
    };
    assert_eq!(
        String::from_utf8(stdout).unwrap(),
        format!(
            "{:?} Some(2) {:?}",
            Some(512u64 << 20),
            vec![b"/vendor".to_vec()]
        )
    );
    assert_eq!(
        ask(&socket, &Request::Check),
        Some(Answer::Checked {
            build: poet_sandbox_engine::build(),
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
    assert_eq!(ask(&socket, &run(&["hog"])), ran(End::OutOfMemory));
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
    fs::remove_file(root.join("bin/echo")).unwrap();
    // The program went from the root, and the next command's image is refreshed from it.
    assert_eq!(
        ask(&socket, &Request::Run(request)),
        ran(End::NotStarted(NotStarted::NotFound))
    );
    // Standard error comes apart from the output.
    assert_eq!(
        ask(&socket, &run(&["both"])),
        Some(Answer::Ran {
            end: End::Code(0),
            stdout: b"out".to_vec(),
            stderr: b"err".to_vec(),
            truncated: false,
        })
    );
    // The command starts in its folder with the environment: HOME and PATH, the network's, then
    // its own, a later value of a name in the place of the first.
    let request = RunRequest {
        argv: vec![b"env".to_vec()],
        dir: Some(b"/work".to_vec()),
        env: vec![
            (b"A".to_vec(), b"1".to_vec()),
            (b"HOME".to_vec(), b"/home".to_vec()),
        ],
    };
    let Some(Answer::Ran { stdout, .. }) = ask(&socket, &Request::Run(request)) else {
        panic!("env did not run");
    };
    let text = String::from_utf8(stdout).unwrap();
    assert!(
        text.starts_with("/work HOME=/home PATH=/usr/local/bin:"),
        "{text}"
    );
    assert!(text.ends_with(" A=1"), "{text}");
    // A name a program cannot be given is not started.
    let request = RunRequest {
        argv: vec![b"env".to_vec()],
        dir: None,
        env: vec![(b"A=B".to_vec(), b"1".to_vec())],
    };
    assert_eq!(
        ask(&socket, &Request::Run(request)),
        ran(End::NotStarted(NotStarted::Other))
    );
    // Output reaches the host while the command runs, and a host that ends the connection then has
    // it already.
    let mut stream = UnixStream::connect(&socket).unwrap();
    write_request(&mut stream, &run(&["speak"])).unwrap();
    let first = read_frame(&mut stream, ANSWER_LIMIT).unwrap().unwrap();
    assert_eq!(
        Answer::decode(&first).unwrap(),
        Answer::Output {
            stream: poet_sandbox::Stream::Stdout,
            data: b"first".to_vec()
        }
    );
    drop(stream);
    assert_eq!(ask(&socket, &Request::Ping), Some(Answer::Pong));
}

/// On a terminal, the runner's pseudo-terminal carries the command's output, a resize is a window
/// change the world is sent, and the interrupt key an interrupt, not a byte.
#[cfg(target_os = "macos")]
#[test]
fn a_terminal_commands_resize_and_interrupt_key_reach_its_world_as_signals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    executable(&root.join("bin/term"));
    let socket = serve(dir.path(), &root, vec![]);
    let ran = |end| {
        Some(Answer::Ran {
            end,
            stdout: vec![],
            stderr: vec![],
            truncated: false,
        })
    };
    let mut stream = UnixStream::connect(&socket).unwrap();
    let terminal = Request::Terminal {
        run: RunRequest {
            argv: vec![b"term".to_vec()],
            dir: None,
            env: vec![],
        },
        rows: 24,
        cols: 80,
    };
    write_request(&mut stream, &terminal).unwrap();
    let mut shown = String::new();
    let next = |stream: &mut UnixStream| {
        Answer::decode(&read_frame(stream, ANSWER_LIMIT).unwrap().unwrap()).unwrap()
    };
    while !shown.contains("ready") {
        match next(&mut stream) {
            Answer::Output { data, .. } => shown.push_str(&String::from_utf8_lossy(&data)),
            other => panic!("{other:?}"),
        }
    }
    write_request(
        &mut stream,
        &Request::Resize {
            rows: 40,
            cols: 100,
        },
    )
    .unwrap();
    while !shown.contains("winch") {
        match next(&mut stream) {
            Answer::Output { data, .. } => shown.push_str(&String::from_utf8_lossy(&data)),
            other => panic!("{other:?}"),
        }
    }
    write_request(&mut stream, &Request::Input(b"\x03".to_vec())).unwrap();
    loop {
        match next(&mut stream) {
            Answer::Output { .. } | Answer::Peak { .. } => continue,
            end => {
                assert_eq!(Some(end), ran(End::Code(130)));
                break;
            }
        }
    }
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
        root_image: None,
        grants,
        disks: vec![],
        relay: None,
        proxy_port: 27631,
        ports: vec![],
        overlay: None,
        memory_mib: None,
        cpus: None,
        read_ahead: None,
    };
    std::thread::spawn(move || poet_sandbox_engine::runner::serve(args, &mut FakePlatform));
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

/// A change to a large world refreshes it into an image of only what changed, over the image packed
/// whole as its base: the next command maps both and sees every file, and the scratch folder holds
/// only the image and its base.
#[test]
fn a_change_is_refreshed_into_an_image_over_the_line_base() {
    let dir = tempfile::tempdir().unwrap();
    let (root, docs) = (dir.path().join("root"), dir.path().join("docs"));
    for name in ["cat", "image", "base"] {
        executable(&root.join("bin").join(name));
    }
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("large.bin"), vec![7u8; 4 << 20]).unwrap();
    fs::write(docs.join("notes.txt"), "first").unwrap();
    let socket = serve(
        dir.path(),
        &root,
        vec![GrantArg {
            host: docs.clone(),
            guest: "/docs".into(),
            read_only: true,
        }],
    );
    let say = |argv: &[&str]| stdout_of(ask(&socket, &run(argv)));
    assert_eq!(say(&["base"]), b"none", "the first image is packed whole");
    // The world's own peak memory comes before the run's end.
    assert_eq!(ask_with_peak(&socket, &run(&["base"])).1, Some(3 << 20));
    let whole = say(&["image"]);
    fs::write(docs.join("notes.txt"), "again").unwrap();
    assert_eq!(say(&["cat", "/docs/notes.txt"]), b"again");
    assert_eq!(say(&["base"]), whole, "the whole image is the base");
    assert_eq!(say(&["cat", "/docs/large.bin"]).len(), 4 << 20);
    fs::write(docs.join("notes.txt"), "third").unwrap();
    assert_eq!(say(&["cat", "/docs/notes.txt"]), b"third");
    assert_eq!(
        say(&["base"]),
        whole,
        "a later refresh keeps the line's base"
    );
    let mut left: Vec<_> = fs::read_dir(dir.path().join("s"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".img"))
        .collect();
    left.sort();
    let mut want = vec![
        String::from_utf8(whole).unwrap(),
        String::from_utf8(say(&["image"])).unwrap(),
    ];
    want.sort();
    assert_eq!(left, want, "only the image and its base are kept");
}

/// A command the host asks the runner to keep runs with no layer until it waits; the world is kept
/// in the scratch folder with a link to the image it saw, which a later pack does not remove. A
/// runner of a clone runs it with the host's input. A command that ends first, or that belljar
/// cannot keep, is said so, and leaves no file.
#[test]
fn a_kept_command_is_kept_in_the_scratch_folder_and_a_clone_runner_runs_it_with_its_input() {
    use poet_sandbox_engine::protocol::{kept_files, write_asked, Asked, CloneArgs};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    for program in ["wait", "threads", "echo", "image"] {
        executable(&root.join("bin").join(program));
    }
    let socket = serve(dir.path(), &root, vec![]);
    let scratch = dir.path().join("s");
    let keep = |argv: &[&str]| {
        let mut stream = UnixStream::connect(&socket).unwrap();
        let request = RunRequest {
            argv: argv.iter().map(|w| w.as_bytes().to_vec()).collect(),
            dir: None,
            env: vec![],
        };
        write_asked(&mut stream, &Asked::Keep(request)).unwrap();
        read_frame(&mut stream, ANSWER_LIMIT)
            .unwrap()
            .map(|frame| Answer::decode(&frame).unwrap())
    };
    let ended = |end| {
        Some(Answer::Ran {
            end,
            stdout: vec![],
            stderr: vec![],
            truncated: false,
        })
    };
    assert_eq!(keep(&["echo"]), ended(End::Code(7)));
    assert_eq!(keep(&["threads"]), ended(End::KeepRefused));
    assert_eq!(
        keep(&["missing"]),
        ended(End::NotStarted(NotStarted::NotFound))
    );
    let Some(Answer::Kept {
        number,
        digest,
        checked,
        memory,
        output,
    }) = keep(&["wait"])
    else {
        panic!("the command was not kept");
    };
    assert_eq!(
        (digest, memory, output),
        ([0xab; 32], 4 << 20, b"ready\n".to_vec())
    );
    let (state, image) = kept_files(&scratch, number);
    assert!(state.is_file() && image.is_file());
    // Only the kept world's files are left of the attempts.
    let kept: Vec<String> = fs::read_dir(&scratch)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("kept-"))
        .collect();
    assert_eq!(kept.len(), 2, "{kept:?}");
    // A host's edit packs the world again: the kept image stays.
    fs::write(root.join("new.txt"), "x").unwrap();
    let packed = stdout_of(ask(&socket, &run(&["image"])));
    assert_ne!(packed, image.file_name().unwrap().as_encoded_bytes());
    assert!(image.is_file());

    let clone_socket = dir.path().join("c.sock");
    let args = CloneArgs {
        socket: clone_socket.clone(),
        state,
        image: image.clone(),
        shared: vec![],
        priority: ClonePriority::Background,
        read_ahead: None,
    };
    std::thread::spawn(move || poet_sandbox_engine::runner::serve_clone(args, &mut FakePlatform));
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&clone_socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "the clone's runner never opened its socket"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ask(&clone_socket, &Request::Ping), Some(Answer::Pong));
    let mut stream = UnixStream::connect(&clone_socket).unwrap();
    write_asked(&mut stream, &Asked::CheckedClone(checked, b"task".to_vec())).unwrap();
    let answer = read_frame(&mut stream, ANSWER_LIMIT)
        .unwrap()
        .map(|frame| Answer::decode(&frame).unwrap());
    // The clone runs at the priority its command line gave.
    let mut expected = b"got:task".to_vec();
    expected.extend_from_slice(image.file_name().unwrap().as_encoded_bytes());
    expected.extend_from_slice(b":Background");
    assert_eq!(stdout_of(answer), expected);
}

/// Keeping a world that mounts a read-only disk pack leaves the pack's bytes in the pack image
/// instead of copying them into `kept-N.img`, and the clone runner receives `--shared` so clones
/// map the same pack read-only.
#[test]
fn a_kept_world_with_a_disk_pack_shares_the_pack_with_its_clone() {
    use poet_sandbox_engine::protocol::{kept_files, write_asked, Asked, CloneArgs, DiskArg};

    let dir = tempfile::tempdir().unwrap();
    let (root, pack_dir, scratch) = (
        dir.path().join("root"),
        dir.path().join("pack"),
        dir.path().join("s"),
    );
    executable(&root.join("bin/wait"));
    fs::create_dir_all(&pack_dir).unwrap();
    fs::create_dir_all(&scratch).unwrap();
    let payload = vec![0x5a_u8; 4 << 20];
    fs::write(pack_dir.join("blob.bin"), &payload).unwrap();
    let pack_img = dir.path().join("pack.img");
    poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(&pack_dir), &pack_img).unwrap();

    let socket = dir.path().join("a.sock");
    let args = RunnerArgs {
        socket: socket.clone(),
        scratch: scratch.clone(),
        root,
        root_image: None,
        grants: vec![],
        disks: vec![DiskArg {
            image: pack_img.clone(),
            guest: "/pack".into(),
        }],
        relay: None,
        proxy_port: 27631,
        ports: vec![],
        overlay: None,
        memory_mib: None,
        cpus: None,
        read_ahead: None,
    };
    let shared_for_clone = args.shared_paths();
    assert_eq!(shared_for_clone, vec![pack_img.clone()]);
    std::thread::spawn(move || poet_sandbox_engine::runner::serve(args, &mut FakePlatform));
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&socket).is_err() {
        assert!(Instant::now() < deadline, "runner did not open its socket");
        std::thread::sleep(Duration::from_millis(5));
    }

    let mut stream = UnixStream::connect(&socket).unwrap();
    write_asked(
        &mut stream,
        &Asked::Keep(RunRequest {
            argv: vec![b"wait".to_vec()],
            dir: None,
            env: vec![],
        }),
    )
    .unwrap();
    let answer = read_frame(&mut stream, ANSWER_LIMIT)
        .unwrap()
        .map(|frame| Answer::decode(&frame).unwrap());
    let Some(Answer::Kept {
        number, checked, ..
    }) = answer
    else {
        panic!("expected Kept, got {answer:?}");
    };
    let (state, image) = kept_files(&scratch, number);
    let kept_len = fs::metadata(&image).unwrap().len();
    assert!(
        kept_len < (1 << 20),
        "kept image ({kept_len} bytes) must reference shared pack instead of copying 4 MiB"
    );
    let mapped = poet_vm_layer::MappedImage::open_with(&image, None, &[pack_img.as_path()])
        .expect("kept image opens with shared pack");
    let entry = mapped
        .image()
        .find(b"pack/blob.bin")
        .unwrap()
        .expect("pack/blob.bin present");
    assert_eq!(mapped.image().content(&entry).unwrap().len(), payload.len());

    let clone_socket = dir.path().join("c.sock");
    let clone_args = CloneArgs {
        socket: clone_socket.clone(),
        state,
        image: image.clone(),
        shared: shared_for_clone,
        priority: ClonePriority::Normal,
        read_ahead: None,
    };
    std::thread::spawn(move || {
        poet_sandbox_engine::runner::serve_clone(clone_args, &mut FakePlatform)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&clone_socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "clone runner did not open its socket"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut stream = UnixStream::connect(&clone_socket).unwrap();
    write_asked(&mut stream, &Asked::CheckedClone(checked, b"pack".to_vec())).unwrap();
    let answer = read_frame(&mut stream, ANSWER_LIMIT)
        .unwrap()
        .map(|frame| Answer::decode(&frame).unwrap());
    let mut expected = b"got:pack".to_vec();
    expected.extend_from_slice(image.file_name().unwrap().as_encoded_bytes());
    expected.extend_from_slice(b":Normal:shared=1");
    assert_eq!(stdout_of(answer), expected);
}

#[test]
fn cold_read_ahead_ranges_are_passed_once_at_startup_for_world_and_clone() {
    use std::sync::{Arc, Mutex};

    use poet_sandbox_engine::protocol::{
        kept_files, write_asked, write_read_ahead_file, Asked, CloneArgs, DiskArg, ReadAheadRange,
        ReadAheadTarget,
    };
    use poet_sandbox_engine::runner::ReadAhead;

    #[derive(Clone, Default)]
    struct RecordedCall {
        image_present: bool,
        shared: Vec<PathBuf>,
        ranges: Vec<(poet_vm_image::Holder, u64, u64)>,
    }

    struct RecordingPlatform {
        calls: Arc<Mutex<Vec<RecordedCall>>>,
    }

    impl poet_vm::Platform for RecordingPlatform {
        fn snapshot(
            &mut self,
            world: &poet_vm::World,
            path: &Path,
        ) -> Result<poet_vm::Snapshot, poet_vm::Error> {
            FakePlatform.snapshot(world, path)
        }

        fn run(&mut self, world: &poet_vm::World) -> Result<poet_vm::Outcome, poet_vm::Error> {
            FakePlatform.run(world)
        }
    }

    impl ReadAhead for RecordingPlatform {
        fn read_ahead_image(
            &self,
            world: &poet_vm::World,
            ranges: &[(poet_vm_image::Holder, u64, u64)],
        ) -> Result<usize, poet_vm::Error> {
            self.calls.lock().unwrap().push(RecordedCall {
                image_present: world.image.is_some(),
                shared: world.shared.clone(),
                ranges: ranges.to_vec(),
            });
            Ok(ranges.len())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let (root, pack_dir, scratch) = (
        dir.path().join("root"),
        dir.path().join("pack"),
        dir.path().join("s"),
    );
    executable(&root.join("bin/wait"));
    executable(&root.join("bin/echo"));
    fs::create_dir_all(&pack_dir).unwrap();
    fs::create_dir_all(&scratch).unwrap();
    fs::write(pack_dir.join("data.bin"), vec![0x42_u8; 64 << 10]).unwrap();
    let pack_img = dir.path().join("pack.img");
    poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(&pack_dir), &pack_img).unwrap();

    let ra_file = dir.path().join("ra.txt");
    let expected_ranges = vec![
        ReadAheadRange::shared(0, 4096, 32768),
        ReadAheadRange::new(ReadAheadTarget::Image, 0, 4096),
        // Zero-length range must be filtered out before calling the platform.
        ReadAheadRange::shared(0, 0, 0),
    ];
    write_read_ahead_file(&ra_file, &expected_ranges).unwrap();

    let world_calls = Arc::new(Mutex::new(Vec::new()));
    let socket = dir.path().join("a.sock");
    let args = RunnerArgs {
        socket: socket.clone(),
        scratch: scratch.clone(),
        root,
        root_image: None,
        grants: vec![],
        disks: vec![DiskArg {
            image: pack_img.clone(),
            guest: "/pack".into(),
        }],
        relay: None,
        proxy_port: 27631,
        ports: vec![],
        overlay: None,
        memory_mib: None,
        cpus: None,
        read_ahead: Some(ra_file.clone()),
    };
    let shared_for_clone = args.shared_paths();
    let platform_calls = Arc::clone(&world_calls);
    std::thread::spawn(move || {
        let mut platform = RecordingPlatform {
            calls: platform_calls,
        };
        poet_sandbox_engine::runner::serve_with_read_ahead(args, &mut platform)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&socket).is_err() {
        assert!(Instant::now() < deadline, "runner did not open its socket");
        std::thread::sleep(Duration::from_millis(5));
    }

    // Multiple turns run without re-issuing startup read-ahead. Shared ranges are prefetched
    // before packing (overlapping with startup), and packed-image ranges right after packing.
    assert_eq!(ask(&socket, &Request::Ping), Some(Answer::Pong));
    let _ = ask(&socket, &run(&["echo", "one"]));
    let _ = ask(&socket, &run(&["echo", "two"]));
    {
        let recorded = world_calls.lock().unwrap();
        assert_eq!(
            recorded.len(),
            2,
            "shared ranges prefetch before packing and image ranges after packing"
        );
        assert!(!recorded[0].image_present);
        assert_eq!(recorded[0].shared, vec![pack_img.clone()]);
        assert_eq!(
            recorded[0].ranges,
            vec![(poet_vm_image::Holder::Shared(0), 4096, 32768)]
        );
        assert!(recorded[1].image_present);
        assert!(recorded[1].shared.is_empty());
        assert_eq!(
            recorded[1].ranges,
            vec![(poet_vm_image::Holder::Image, 0, 4096)]
        );
    }

    // Keep the world and verify clone runner also passes read-ahead once at startup.
    let mut stream = UnixStream::connect(&socket).unwrap();
    write_asked(
        &mut stream,
        &Asked::Keep(RunRequest {
            argv: vec![b"wait".to_vec()],
            dir: None,
            env: vec![],
        }),
    )
    .unwrap();
    let Some(Answer::Kept {
        number, checked, ..
    }) = read_frame(&mut stream, ANSWER_LIMIT)
        .unwrap()
        .map(|frame| Answer::decode(&frame).unwrap())
    else {
        panic!("expected Kept");
    };
    let (state, image) = kept_files(&scratch, number);

    let clone_calls = Arc::new(Mutex::new(Vec::new()));
    let clone_socket = dir.path().join("c.sock");
    let clone_args = CloneArgs {
        socket: clone_socket.clone(),
        state,
        image: image.clone(),
        shared: shared_for_clone,
        priority: ClonePriority::Normal,
        read_ahead: Some(ra_file),
    };
    let clone_recorded = Arc::clone(&clone_calls);
    std::thread::spawn(move || {
        let mut platform = RecordingPlatform {
            calls: clone_recorded,
        };
        poet_sandbox_engine::runner::serve_clone_with_read_ahead(clone_args, &mut platform)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&clone_socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "clone runner did not open its socket"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut stream = UnixStream::connect(&clone_socket).unwrap();
    write_asked(&mut stream, &Asked::CheckedClone(checked, b"go".to_vec())).unwrap();
    let _ = read_frame(&mut stream, ANSWER_LIMIT).unwrap();
    let recorded = clone_calls.lock().unwrap();
    assert_eq!(
        recorded.len(),
        1,
        "clone read-ahead must run once at startup"
    );
    assert!(recorded[0].image_present);
    assert_eq!(recorded[0].shared, vec![pack_img]);
    assert_eq!(
        recorded[0].ranges,
        vec![
            (poet_vm_image::Holder::Shared(0), 4096, 32768),
            (poet_vm_image::Holder::Image, 0, 4096),
        ]
    );
}

#[test]
fn cold_read_ahead_coalescing_and_carboy_metadata_prefix_bounds() {
    use poet_sandbox::SwarmWave;
    use poet_sandbox_engine::{
        ReadAheadRange, ReadAheadTarget, DEFAULT_MAX_PARALLEL_READ_AHEAD,
        DEFAULT_READ_AHEAD_MAX_GAP_BYTES,
    };

    assert_eq!(DEFAULT_READ_AHEAD_MAX_GAP_BYTES, 64 << 10);
    assert_eq!(DEFAULT_MAX_PARALLEL_READ_AHEAD, 4);
    assert_eq!(
        SwarmWave::cold_readahead_friendly().max_in_flight(),
        DEFAULT_MAX_PARALLEL_READ_AHEAD
    );
    assert_eq!(
        SwarmWave::cold_readahead_friendly().cooldown(),
        Duration::ZERO
    );

    // Gap-bounded coalescing: merges <= 64 KiB gaps, preserves >= 256 KiB separation,
    // drops zero-length entries, and isolates distinct targets.
    let gap_64k = DEFAULT_READ_AHEAD_MAX_GAP_BYTES;
    let gap_256k = 256 << 10;
    let input = vec![
        ReadAheadRange::shared(0, 64 << 10, 0), // zero-length ignored
        ReadAheadRange::shared(0, 1 << 20, 32 << 10),
        // Exactly 64 KiB gap from end of [1 MiB, 1 MiB + 32 KiB) -> merges.
        ReadAheadRange::shared(0, (1 << 20) + (32 << 10) + gap_64k, 16 << 10),
        // 256 KiB gap after that -> must NOT merge.
        ReadAheadRange::shared(
            0,
            (1 << 20) + (32 << 10) + gap_64k + (16 << 10) + gap_256k,
            48 << 10,
        ),
        // Overlapping range on same target merges.
        ReadAheadRange::shared(
            0,
            (1 << 20) + (32 << 10) + gap_64k + (16 << 10) + gap_256k + (16 << 10),
            64 << 10,
        ),
        // Different target stays separate even at identical offset.
        ReadAheadRange::new(ReadAheadTarget::Image, 1 << 20, 16 << 10),
    ];
    let coalesced = ReadAheadRange::coalesce(&input, DEFAULT_READ_AHEAD_MAX_GAP_BYTES);
    assert_eq!(
        coalesced,
        vec![
            ReadAheadRange::new(ReadAheadTarget::Image, 1 << 20, 16 << 10),
            ReadAheadRange::shared(0, 1 << 20, (32 << 10) + gap_64k + (16 << 10)),
            ReadAheadRange::shared(
                0,
                (1 << 20) + (32 << 10) + gap_64k + (16 << 10) + gap_256k,
                80 << 10,
            ),
        ]
    );

    // Exact carboy v2 metadata prefix matches poet_vm_image::Image::layout().data_off.
    let dir = tempfile::tempdir().unwrap();
    let src_dir = dir.path().join("tree");
    fs::create_dir_all(src_dir.join("sub")).unwrap();
    fs::write(src_dir.join("sub/a.bin"), vec![0xABu8; 32 << 10]).unwrap();
    fs::write(src_dir.join("sub/b.bin"), vec![0xCDu8; 64 << 10]).unwrap();
    let img_path = dir.path().join("sample.img");
    poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(&src_dir), &img_path).unwrap();

    let raw = fs::read(&img_path).unwrap();
    let parsed = poet_vm_image::Image::open(&raw).unwrap();
    let expected_data_off = parsed.layout().data_off;
    let meta = ReadAheadRange::carboy_metadata(ReadAheadTarget::Shared(0), &img_path).unwrap();
    assert_eq!(meta, ReadAheadRange::shared(0, 0, expected_data_off));

    // for_cold_shared prepends metadata and coalesces nearby data ranges without bridging large gaps.
    let far_off = expected_data_off + (512 << 10);
    let plan = ReadAheadRange::for_cold_shared(
        0,
        &img_path,
        &[
            ReadAheadRange::shared(0, expected_data_off + (16 << 10), 16 << 10),
            ReadAheadRange::shared(0, far_off, 16 << 10),
        ],
        DEFAULT_READ_AHEAD_MAX_GAP_BYTES,
    )
    .unwrap();
    assert_eq!(
        plan,
        vec![
            ReadAheadRange::shared(0, 0, expected_data_off + (32 << 10)),
            ReadAheadRange::shared(0, far_off, 16 << 10),
        ]
    );

    // Rejects invalid magic, short header, and truncated file body.
    let bad_magic = dir.path().join("bad_magic.img");
    fs::write(&bad_magic, vec![0u8; 512]).unwrap();
    assert!(
        ReadAheadRange::carboy_metadata(ReadAheadTarget::Image, &bad_magic)
            .unwrap_err()
            .contains("invalid magic")
    );
    let truncated = dir.path().join("truncated.img");
    fs::write(&truncated, &raw[..raw.len() - 16]).unwrap();
    assert!(
        ReadAheadRange::carboy_metadata(ReadAheadTarget::Image, &truncated)
            .unwrap_err()
            .contains("does not match header total")
    );
}

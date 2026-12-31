//! A product runs poet-sandbox's VM sandbox through `poet-sandbox-vm` alone, never through the
//! command: prepare, open, run a command, finish, apply, and sign the receipt. It needs a real
//! machine, so it is ignored by default. The world's root is potion's userland pack, cloned from
//! the packs' folder `POET_SANDBOX_TEST_TOOLCHAINS`, which a first run keeps:
//!
//! POET_SANDBOX_TEST_TOOLCHAINS=$HOME/.chrysopoet/poet-sandbox/toolchains cargo test -p poet-sandbox-consumer --test vm_library -- --ignored

#![cfg(target_os = "macos")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use poet_sandbox::GuestCommand;
use poet_sandbox_policy::{PolicyFile, Source};

#[path = "vm_library/compute.rs"]
mod compute;

#[path = "vm_library/boundary.rs"]
mod boundary;

#[path = "vm_library/effects.rs"]
mod effects;

#[test]
#[ignore = "needs the userland pack and signed VM runner"]
fn named_actions_rewind_stale_conflict_and_reviewed_apply() {
    use poet_sandbox::GuestExit;
    use poet_sandbox_vm::review::{Failure, Named};
    let scratch = tempfile::tempdir().unwrap();
    let (vm, project, _) = composed(scratch.path());
    let project = fs::canonicalize(project).unwrap();
    let open = |name: &str| {
        let file = poet_sandbox_policy::default_file(2);
        let prepared = vm
            .prepare(&project, file, &Source::Default, &|_| {})
            .unwrap();
        Named::open(&vm, name.to_string(), prepared).unwrap()
    };
    let shell = |script: &str| GuestCommand::new(["sh", "-ec", script]);
    let first = project.join("first");
    let last = project.join("last");
    let (session, out) = open("review").exec(1, shell("printf one >first")).unwrap();
    assert_eq!(out.exit, GuestExit::Code(0));
    let (session, out) = session.exec(2, shell("cat first >last")).unwrap();
    assert_eq!(out.exit, GuestExit::Code(0));
    let review = session.finish().unwrap();
    assert_eq!(review.name(), "review");
    assert_eq!(review.actions().len(), 2);
    let index = review.actions()[1].index;
    assert_eq!(review.receipt().commands[index].argv[2], "cat first >last");
    assert_eq!(
        review.actions()[index].changes.added[0].path,
        Path::new("last")
    );
    let review = review.rewind().unwrap();
    assert_eq!(review.actions().len(), 1);
    assert_eq!(review.receipt().commands.len(), 2);
    assert!(!first.exists() && !last.exists());
    let result = review.apply(0, |action| action.revision == 1).unwrap();
    assert!(result.refused.is_empty());
    assert_eq!(fs::read(&first).unwrap(), b"one");
    assert!(!last.exists());

    let edit = |name: &str| open(name).exec(3, shell("printf two >first")).unwrap().0;
    edit("discard").finish().unwrap().discard().unwrap();
    let stale = edit("stale").finish().unwrap();
    assert!(matches!(
        stale.apply(0, |a| a.revision == 4),
        Err(Failure::Stale)
    ));
    assert!(matches!(
        edit("overlap").exec(4, shell("printf three >first")),
        Err(Failure::Unsupported)
    ));
    assert_eq!(fs::read(&first).unwrap(), b"one");
    let failed = open("failed")
        .exec(4, shell("printf no >last; exit 1"))
        .unwrap()
        .0
        .finish()
        .unwrap();
    assert!(matches!(
        failed.apply(0, |_| true),
        Err(Failure::Unsupported)
    ));
    assert!(!last.exists());
    let conflict = edit("conflict").finish().unwrap();
    fs::write(&first, b"host").unwrap();
    assert_eq!(conflict.apply(0, |_| true).unwrap().refused.len(), 1);
    assert_eq!(fs::read(&first).unwrap(), b"host");
}

#[test]
#[ignore = "needs the userland pack (POET_SANDBOX_TEST_TOOLCHAINS) and the hypervisor entitlement"]
fn composed_read_stops_on_revocation() {
    use poet_sandbox_vm::{Read, Refused};
    use std::time::{Duration, Instant};

    let scratch = tempfile::tempdir().unwrap();
    let (vm, project, tools) = composed(scratch.path());
    let project = fs::canonicalize(project).unwrap();
    fs::write(project.join("hello.txt"), "broader fallback").unwrap();
    fs::write(tools.join("hello.txt"), "original grant").unwrap();
    let prepare = || {
        let file = PolicyFile {
            memory_mib: 512,
            cpus: 2,
            ..poet_sandbox_policy::default_file(2)
        };
        let mut prepared = vm
            .prepare(&project, file, &Source::Default, &|_| {})
            .unwrap();
        prepared.add_read_only(&tools, "/tools");
        prepared
    };
    let read = |id| Read {
        id,
        path: "/tools/hello.txt",
        deadline: Instant::now() + Duration::from_secs(30),
        cancelled: Arc::default(),
    };
    let mut granted = true;
    let run = |id, live| {
        let mut checks = 0;
        let report = vm
            .guarded_read(prepare(), read(id), |op, request| {
                checks += 1;
                live && op.path == "/tools/hello.txt"
                    && request.source == project
                    && request.grants.len() == 1
                    && request.grants[0].host == tools
                    && request.grants[0].guest == "/tools"
                    && request.grants[0].access == poet_sandbox::Access::ReadOnly
            })
            .unwrap();
        assert_eq!(report.id, id);
        assert_eq!(checks, if live { 2 } else { 1 });
        report.result
    };
    let (out, receipt) = run(41, granted).unwrap();
    assert_eq!(out.exit, poet_sandbox::GuestExit::Code(0));
    assert_eq!(out.stdout, b"original grant");
    assert!(!out.truncated);
    assert!(receipt.applied.is_empty());
    assert_eq!(receipt.commands.len(), 1);
    assert_eq!(
        receipt.commands[0].argv,
        ["/usr/bin/cat", "/tools/hello.txt"]
    );
    granted = false;
    assert!(matches!(run(42, granted), Err(Refused::Grant)));
    let mut checks = 0;
    let during_open = vm
        .guarded_read(prepare(), read(43), |_, _| {
            checks += 1;
            checks == 1
        })
        .unwrap();
    assert_eq!(checks, 2);
    assert!(matches!(during_open.result, Err(Refused::Grant)));
    let mut invalid = read(44);
    invalid.path = "/tools/../work/hello.txt";
    let mut expired = read(45);
    expired.deadline = Instant::now();
    let cancelled = read(46);
    cancelled
        .cancelled
        .store(true, std::sync::atomic::Ordering::SeqCst);
    for (op, reason) in [
        (invalid, Refused::Grant),
        (expired, Refused::Deadline),
        (cancelled, Refused::Cancelled),
    ] {
        let report = vm.guarded_read(prepare(), op, |_, _| true).unwrap();
        assert!(matches!(report.result, Err(why) if why == reason));
    }
    assert_eq!(
        fs::read(project.join("hello.txt")).unwrap(),
        b"broader fallback"
    );
    assert_eq!(
        fs::read(tools.join("hello.txt")).unwrap(),
        b"original grant"
    );
}

/// The runner beside this test's binary, copied into `dir` and signed with the hypervisor
/// entitlement, as a product installs it.
fn signed_runner(dir: &Path) -> PathBuf {
    // The runner is a binary of the build, in a folder above this test's binary.
    let exe = std::env::current_exe().unwrap();
    let built = exe
        .ancestors()
        .map(|dir| dir.join("poet-sandbox-vm-runner"))
        .find(|runner| runner.is_file())
        .unwrap_or_default();
    assert!(
        built.is_file(),
        "build the runner first: cargo build --workspace"
    );
    let runner = dir.join("poet-sandbox-vm-runner");
    fs::copy(&built, &runner).unwrap();
    let entitlements = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../poet-sandbox-engine/hypervisor.entitlements");
    let signed = Command::new("codesign")
        .args(["-s", "-", "-f", "--entitlements"])
        .arg(&entitlements)
        .arg(&runner)
        .status()
        .unwrap();
    assert!(signed.success());
    runner
}

/// A VM sandbox composed in `scratch` as a product composes it: a home of its own with the
/// userland pack cloned into it, the fake secret store, and a signed runner. Gives the sandbox,
/// the project folder and a folder of tools.
fn composed(scratch: &Path) -> (poet_sandbox_vm::Vm, PathBuf, PathBuf) {
    let home = scratch.join("home");
    let project = scratch.join("project");
    let tools = scratch.join("tools");
    for dir in [&home, &project, &tools] {
        fs::create_dir_all(dir).unwrap();
    }
    // The userland pack and its lock, cloned from the packs' folder a first run filled.
    let source = PathBuf::from(
        std::env::var("POET_SANDBOX_TEST_TOOLCHAINS").expect("POET_SANDBOX_TEST_TOOLCHAINS"),
    );
    let lock = fs::read_to_string(source.join(poet_sandbox_vm::ROOT_LOCK)).unwrap();
    let pack = lock
        .lines()
        .find_map(|line| line.strip_prefix("digest = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("the root lock names its pack")
        .to_string();
    let into = home.join(".chrysopoet/poet-sandbox/toolchains");
    fs::create_dir_all(&into).unwrap();
    fs::write(into.join(poet_sandbox_vm::ROOT_LOCK), &lock).unwrap();
    assert!(Command::new("cp")
        .args(["-c", "-R", "-p"])
        .arg(source.join(&pack))
        .arg(into.join(&pack))
        .status()
        .unwrap()
        .success());
    let locations = poet_sandbox_data::Locations::at(home.clone(), home.clone());
    locations.locate_or_create_workspace(&project).unwrap();
    // The product composes the secret store: here the fake one, so the test leaves nothing in the
    // user's Keychain.
    let secrets = poet_sandbox_vm::Secrets::new(
        locations,
        Arc::new(poet_sandbox_testkit::FakeSecretStore::default()),
    );
    let vm = poet_sandbox_vm::Vm::new(secrets, signed_runner(scratch), Arc::default());

    (vm, project, tools)
}

#[test]
#[ignore = "needs the userland pack (POET_SANDBOX_TEST_TOOLCHAINS) and the hypervisor entitlement"]
fn a_product_runs_a_sandbox_session_through_the_library_alone() {
    let scratch = tempfile::tempdir().unwrap();
    let (vm, project, tools) = composed(scratch.path());
    fs::write(tools.join("hello.txt"), "from the product").unwrap();
    let file = PolicyFile {
        memory_mib: 512,
        cpus: 2,
        ..poet_sandbox_policy::default_file(2)
    };
    let source = Source::find(None, false, vm.workspace_policy(&project).as_deref());
    assert_eq!(source, Source::Default, "the workspace has no policy yet");
    let mut prepared = vm.prepare(&project, file, &source, &|_| {}).unwrap();
    prepared.add_read_only(&tools, "/tools");
    let mut session = vm.open(prepared).unwrap();
    let outcome = session
        .session()
        .exec(GuestCommand::new([
            "sh",
            "-c",
            "cat /tools/hello.txt > made.txt",
        ]))
        .unwrap();
    assert_eq!(outcome.exit, poet_sandbox::GuestExit::Code(0));
    let mut run = session.finish().unwrap();
    assert_eq!(run.receipt.policy.as_deref(), Some("default"));
    run.apply().unwrap();
    assert_eq!(
        fs::read_to_string(project.join("made.txt")).unwrap(),
        "from the product"
    );
    let receipt = vm.receipt_json(&run.receipt).unwrap();
    let signature = vm.sign(&receipt).unwrap();
    let document = serde_json::json!({"receipt": receipt, "signature": signature});
    assert!(poet_sandbox_receipt::verify(&document).is_ok());
}

/// A product talks to its own program in a guest over a typed channel: it listens on a
/// socket, grants it, and the program connects at `127.0.0.1:PORT`. Messages come back whole and in
/// order, and two small messages in a row are not held back by Nagle's algorithm: a held message
/// waits for the guest's delayed acknowledgement, about 40 ms, which the bound on the median below
/// catches.
/// It needs the guest's end built for Linux, `poet-sandbox-channel`'s example `echo`:
///
/// POET_SANDBOX_TEST_CHANNEL_GUEST=<target>/aarch64-unknown-linux-musl/release/examples/echo
#[test]
#[ignore = "needs the userland pack (POET_SANDBOX_TEST_TOOLCHAINS), the hypervisor entitlement and the channel's guest example"]
fn a_product_talks_to_its_guest_program_over_a_typed_channel() {
    use poet_sandbox_vm::channel::Listener;
    use std::time::{Duration, Instant};

    let scratch = tempfile::tempdir().unwrap();
    let (vm, project, tools) = composed(scratch.path());
    let guest = PathBuf::from(
        std::env::var("POET_SANDBOX_TEST_CHANNEL_GUEST").expect("POET_SANDBOX_TEST_CHANNEL_GUEST"),
    );
    fs::copy(&guest, tools.join("echo")).unwrap();
    // A socket's path must fit the system's socket address, so it is short.
    let sockets = tempfile::Builder::new()
        .prefix("c")
        .tempdir_in("/tmp")
        .unwrap();
    let listener = Listener::bind(sockets.path().join("channel.sock")).unwrap();
    let file = PolicyFile {
        memory_mib: 512,
        cpus: 2,
        ..poet_sandbox_policy::default_file(2)
    };
    let source = Source::find(None, false, None);
    let mut prepared = vm.prepare(&project, file, &source, &|_| {}).unwrap();
    prepared.add_read_only(&tools, "/tools");
    prepared.add_channel(&listener, 7100);
    assert_eq!(prepared.request().sockets[0].port, 7100);
    let mut session = vm.open(prepared).unwrap();

    let host = std::thread::spawn(move || {
        let mut channel = listener.accept().unwrap();
        let mut times = Vec::new();
        for n in 0..50u32 {
            let started = Instant::now();
            channel.send(&n.to_be_bytes()).unwrap();
            channel.send(b"second").unwrap();
            assert_eq!(channel.receive().unwrap().unwrap(), n.to_be_bytes());
            assert_eq!(channel.receive().unwrap().unwrap(), b"second");
            times.push(started.elapsed());
        }
        channel.end().unwrap();
        assert_eq!(
            channel.receive().unwrap(),
            None,
            "the guest ends after the host"
        );
        times.sort();
        times[times.len() / 2]
    });
    let outcome = session
        .session()
        .exec(GuestCommand::new(["/tools/echo", "7100"]))
        .unwrap();
    assert_eq!(
        outcome.exit,
        poet_sandbox::GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&outcome.stderr)
    );
    // Every exchange would wait for an acknowledgement, so the median shows it; one slow exchange
    // of a busy machine does not fail the test.
    let median = host.join().unwrap();
    assert!(
        median < Duration::from_millis(30),
        "an exchange of two small messages took {median:?} at the median"
    );
    let run = session.finish().unwrap();
    assert_eq!(run.receipt.sockets[0].port, 7100);
}

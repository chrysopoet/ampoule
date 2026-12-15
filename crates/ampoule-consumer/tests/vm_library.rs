//! A product runs ampoule's VM sandbox through `ampoule-vm` alone, never through the
//! command: prepare, open, run a command, finish, apply, and sign the receipt. It needs a real
//! machine, so it is ignored by default. Its policies name no image, so they run the one this build
//! pins, cloned from the user's home, where `image/build` and a first use keep it:
//!
//! cargo test -p ampoule-consumer --test vm_library -- --ignored

#![cfg(target_os = "macos")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use ampoule_policy::{PolicyFile, Source};
use ampoule_sandbox::GuestCommand;

/// The runner beside this test's binary, copied into `dir` and signed with the hypervisor
/// entitlement, as a product installs it.
fn signed_runner(dir: &Path) -> PathBuf {
    // The runner is a binary of the build, in a folder above this test's binary.
    let exe = std::env::current_exe().unwrap();
    let built = exe
        .ancestors()
        .map(|dir| dir.join("ampoule-krun-runner"))
        .find(|runner| runner.is_file())
        .unwrap_or_default();
    assert!(
        built.is_file(),
        "build the runner first: cargo build --workspace"
    );
    let runner = dir.join("ampoule-krun-runner");
    fs::copy(&built, &runner).unwrap();
    let entitlements =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ampoule-krun/hypervisor.entitlements");
    let signed = Command::new("codesign")
        .args(["-s", "-", "-f", "--entitlements"])
        .arg(&entitlements)
        .arg(&runner)
        .status()
        .unwrap();
    assert!(signed.success());
    runner
}

/// A VM sandbox composed in `scratch` as a product composes it: a home of its own with the image
/// cloned into it, the fake secret store, and a signed runner. Gives the sandbox, the project
/// folder and a folder of tools. The image is the one this build pins, which the product never
/// names.
fn composed(scratch: &Path) -> (ampoule_vm::Vm, PathBuf, PathBuf) {
    let home = scratch.join("home");
    let project = scratch.join("project");
    let tools = scratch.join("tools");
    for dir in [&home, &project, &tools] {
        fs::create_dir_all(dir).unwrap();
    }
    // The image this build pins, cloned from the user's home to where this home keeps images.
    let digest = ampoule_policy::base_image_digest(std::env::consts::ARCH).unwrap();
    let image_source = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join(".chrysopoet/ampoule/images")
        .join(&digest)
        .join("rootfs");
    assert!(
        image_source.is_dir(),
        "the image this build pins must be built: image/build"
    );
    let image = home
        .join(".chrysopoet/ampoule/images")
        .join(&digest)
        .join("rootfs");
    fs::create_dir_all(image.parent().unwrap()).unwrap();
    assert!(Command::new("cp")
        .args(["-c", "-R", "-p"])
        .arg(&image_source)
        .arg(&image)
        .status()
        .unwrap()
        .success());
    let locations = ampoule_data::Locations::at(home.clone(), home.clone());
    locations.locate_or_create_workspace(&project).unwrap();
    // The product composes the secret store: here the fake one, so the test leaves nothing in the
    // user's Keychain.
    let secrets = ampoule_vm::Secrets::new(
        locations,
        Arc::new(ampoule_testkit::FakeSecretStore::default()),
    );
    let vm = ampoule_vm::Vm::new(secrets, signed_runner(scratch), Arc::default());

    (vm, project, tools)
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_product_runs_a_sandbox_session_through_the_library_alone() {
    let scratch = tempfile::tempdir().unwrap();
    let (vm, project, tools) = composed(scratch.path());
    fs::write(tools.join("hello.txt"), "from the product").unwrap();
    let file = PolicyFile {
        memory_mib: 512,
        cpus: 2,
        ..ampoule_policy::default_file(std::env::consts::ARCH, 2).unwrap()
    };
    let source = Source::find(None, false, vm.workspace_policy(&project).as_deref());
    assert_eq!(source, Source::Default, "the workspace has no policy yet");
    let mut prepared = vm
        .prepare(
            &project,
            file,
            &source,
            ampoule_sandbox::TierChoice::Auto,
            &|_| {},
        )
        .unwrap();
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
    assert_eq!(outcome.exit, ampoule_sandbox::GuestExit::Code(0));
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
    assert!(ampoule_receipt::verify(&document).is_ok());
}

/// A product talks to its own program in a guest over a typed channel: it listens on a
/// socket, grants it, and the program connects at `127.0.0.1:PORT`. Messages come back whole and in
/// order, and two small messages in a row are not held back by Nagle's algorithm: a held message
/// waits for the guest's delayed acknowledgement, about 40 ms, which the bound on the median below
/// catches.
/// It needs the guest's end built for Linux, `ampoule-channel`'s example `echo`:
///
/// AMPOULE_TEST_CHANNEL_GUEST=<target>/aarch64-unknown-linux-musl/release/examples/echo
#[test]
#[ignore = "needs libkrun, the image, the hypervisor entitlement and the channel's guest example"]
fn a_product_talks_to_its_guest_program_over_a_typed_channel() {
    use ampoule_vm::channel::Listener;
    use std::time::{Duration, Instant};

    let scratch = tempfile::tempdir().unwrap();
    let (vm, project, tools) = composed(scratch.path());
    let guest = PathBuf::from(
        std::env::var("AMPOULE_TEST_CHANNEL_GUEST").expect("AMPOULE_TEST_CHANNEL_GUEST"),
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
        ..ampoule_policy::default_file(std::env::consts::ARCH, 2).unwrap()
    };
    let source = Source::find(None, false, None);
    let mut prepared = vm
        .prepare(
            &project,
            file,
            &source,
            ampoule_sandbox::TierChoice::Auto,
            &|_| {},
        )
        .unwrap();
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
        ampoule_sandbox::GuestExit::Code(0),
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

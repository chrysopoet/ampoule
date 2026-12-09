//! A product runs ampoule's VM sandbox through `ampoule-vm` alone (ADR 0049), never through the
//! command: prepare, open, run a command, finish, apply, and sign the receipt. It needs a real
//! machine, so it is ignored by default:
//!
//! AMPOULE_TEST_IMAGE=~/.chrysopoet/ampoule/images/<digest>/rootfs cargo test -p ampoule-consumer --test vm_library -- --ignored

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

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_product_runs_a_sandbox_session_through_the_library_alone() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().join("home");
    let project = scratch.path().join("project");
    let tools = scratch.path().join("tools");
    for dir in [&home, &project, &tools] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(tools.join("hello.txt"), "from the product").unwrap();
    // The image, cloned where this home keeps images.
    let image_source =
        PathBuf::from(std::env::var("AMPOULE_TEST_IMAGE").expect("AMPOULE_TEST_IMAGE"));
    let digest = image_source
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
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
    // user's Keychain (ADR 0066).
    let secrets = ampoule_vm::Secrets::new(
        locations,
        Arc::new(ampoule_testkit::FakeSecretStore::default()),
    );
    let vm = ampoule_vm::Vm::new(secrets, signed_runner(scratch.path()), Arc::default());

    let file = PolicyFile {
        image_digest: digest,
        memory_mib: 512,
        cpus: 2,
        ..ampoule_policy::default_file(std::env::consts::ARCH, 2).unwrap()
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
    assert_eq!(outcome.exit, ampoule_sandbox::GuestExit::Code(0));
    let mut run = session.finish().unwrap();
    assert_eq!(run.receipt.policy.as_deref(), Some("default"));
    run.apply().unwrap();
    assert_eq!(
        fs::read_to_string(project.join("made.txt")).unwrap(),
        "from the product"
    );
    let receipt = ampoule_receipt::receipt_json(&run.receipt);
    let signature = vm.sign(&receipt).unwrap();
    let document = serde_json::json!({"receipt": receipt, "signature": signature});
    assert!(ampoule_receipt::verify(&document).is_ok());
}

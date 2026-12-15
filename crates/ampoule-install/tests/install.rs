//! potion's install world on the real VM sandbox, which takes the belljar tier as the core chooses
//! it. Opt-in: they need the release runners of both tiers (`cargo build --release -p ampoule-krun
//! -p ampoule-belljar`) and the hypervisor entitlement, and no guest image: on the belljar tier a
//! world roots in the kept userland pack, or potion's bootstrap root, so they are ignored by
//! default; run them with `cargo test -p ampoule-install -- --ignored`. Only the packs' tests need
//! the network: a host the policy does not allow is refused, which is the case under test.

#![cfg(unix)]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ampoule_install::VmInstallWorld;
use potion::{InstallError, InstallWorld, Plan};

/// Whether `dir` is in a workspace of this user's, as workroom finds it.
fn in_a_workspace(dir: &std::path::Path) -> bool {
    let locations = ampoule_data::Locations::here().expect("this user's locations");
    match locations.workspace_of(&std::fs::canonicalize(dir).unwrap()) {
        Ok(_) => true,
        Err(ampoule_data::DataError::NoWorkspace { .. }) => false,
        Err(other) => panic!("{other}"),
    }
}

/// The belljar tier's release runner, copied and signed with the hypervisor entitlement, once; none
/// off macOS, where belljar has no platform, or when it is not built.
fn belljar_runner() -> Option<PathBuf> {
    static RUNNER: std::sync::OnceLock<Option<(tempfile::TempDir, PathBuf)>> =
        std::sync::OnceLock::new();
    RUNNER
        .get_or_init(|| {
            let built = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/release/ampoule-belljar-runner");
            if !cfg!(target_os = "macos") || !built.is_file() {
                return None;
            }
            let dir = tempfile::tempdir().unwrap();
            let copy = dir.path().join("ampoule-belljar-runner");
            std::fs::copy(&built, &copy).unwrap();
            let entitlements = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../ampoule-belljar/hypervisor.entitlements");
            let signed = std::process::Command::new("codesign")
                .args(["-s", "-", "-f", "--entitlements"])
                .arg(entitlements)
                .arg(&copy)
                .status()
                .expect("codesign");
            assert!(signed.success(), "the belljar runner could not be signed");
            Some((dir, copy))
        })
        .as_ref()
        .map(|(_, copy)| copy.clone())
}

fn world(timeout: Duration) -> VmInstallWorld {
    let runner =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/release/ampoule-krun-runner");
    world_with_microvm(runner, timeout)
}

/// The install world with the microVM's runner at `microvm`, and the belljar tier's.
fn world_with_microvm(microvm: PathBuf, timeout: Duration) -> VmInstallWorld {
    let secrets = ampoule_vm::Secrets::here().expect("the secret store is here");
    let vm = ampoule_vm::Vm::new(secrets, microvm, Arc::new(AtomicBool::new(false)));
    let vm = match belljar_runner() {
        Some(runner) => vm.with_belljar_runner(runner),
        None => vm,
    };
    VmInstallWorld::new(vm, timeout)
}

fn plan(program: &[&str], hosts: &[&str]) -> Plan {
    Plan {
        kind: potion::Kind::Rust,
        version: "1.100.1".to_string(),
        arch: std::env::consts::ARCH.to_string(),
        program: program.iter().map(|s| s.to_string()).collect(),
        hosts: hosts.iter().map(|s| s.to_string()).collect(),
    }
}

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary folder")
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_program_that_writes_a_file_gives_it_back_to_the_folder() {
    let dir = folder();
    world(Duration::from_secs(120))
        .install(
            &plan(&["sh", "-c", "echo hello > out.txt"], &[]),
            dir.path(),
        )
        .expect("installs");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.txt")).unwrap(),
        "hello\n"
    );
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_host_the_plan_does_not_allow_is_refused() {
    let dir = folder();
    let err = world(Duration::from_secs(120))
        .install(
            &plan(
                &["sh", "-c", "wget -q -O /dev/null https://example.com"],
                &["static.rust-lang.org"],
            ),
            dir.path(),
        )
        .unwrap_err();
    assert_eq!(err, InstallError::Refused);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "a refused install gives back nothing"
    );
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_program_past_its_time_limit_is_timed_out() {
    let dir = folder();
    let err = world(Duration::from_secs(3))
        .install(&plan(&["sleep", "30"], &[]), dir.path())
        .unwrap_err();
    assert_eq!(err, InstallError::TimedOut);
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_failing_program_gives_its_exit_code_and_applies_nothing() {
    let dir = folder();
    let err = world(Duration::from_secs(120))
        .install(
            &plan(&["sh", "-c", "echo partial > half.txt; exit 3"], &[]),
            dir.path(),
        )
        .unwrap_err();
    assert!(
        matches!(err, InstallError::Failed { exit: 3, .. }),
        "{err:?}"
    );
    assert!(
        !dir.path().join("half.txt").exists(),
        "a failed install applies nothing"
    );
}

/// A failed install's standard error reaches the caller as data, so potion can say why an
/// installer stopped; its standard output does not.
#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn a_failing_programs_standard_error_reaches_the_caller() {
    let dir = folder();
    let err = world(Duration::from_secs(120))
        .install(
            &plan(
                &[
                    "sh",
                    "-c",
                    "echo to-stdout; echo checksum mismatch >&2; exit 5",
                ],
                &[],
            ),
            dir.path(),
        )
        .unwrap_err();
    match err {
        InstallError::Failed { exit, stderr } => {
            assert_eq!(exit, 5);
            assert_eq!(stderr, "checksum mismatch\n");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn a_plan_for_another_architecture_is_unavailable_and_nothing_runs() {
    let dir = folder();
    let mut other = plan(&["true"], &[]);
    other.arch = "riscv64".to_string();
    let err = world(Duration::from_secs(5))
        .install(&other, dir.path())
        .unwrap_err();
    assert!(matches!(err, InstallError::Unavailable { .. }));
}

#[test]
#[ignore = "needs the VM sandbox on this machine"]
fn an_install_leaves_no_workspace_behind_whether_it_passes_or_fails() {
    let world = world(Duration::from_secs(120));
    let passed = folder();
    world
        .install(
            &plan(&["sh", "-c", "echo hi > out.txt"], &[]),
            passed.path(),
        )
        .expect("installs");
    assert!(
        !in_a_workspace(passed.path()),
        "a passed install left its workspace"
    );
    let failed = folder();
    let err = world
        .install(&plan(&["sh", "-c", "exit 3"], &[]), failed.path())
        .unwrap_err();
    assert!(
        matches!(err, InstallError::Failed { exit: 3, .. }),
        "{err:?}"
    );
    assert!(
        !in_a_workspace(failed.path()),
        "a failed install left its workspace"
    );
}

/// An install that cannot start, on a home of the test's own with no runner: the workspace it made
/// for its folder is gone all the same. No VM and no network: the guest image's folder is made
/// empty, so nothing is fetched, and the missing runner stops the run before a boot.
#[test]
fn an_install_that_cannot_start_leaves_no_workspace_behind() {
    let dir = folder();
    let home = std::fs::canonicalize(dir.path()).unwrap().join("home");
    let into = home.with_file_name("into");
    std::fs::create_dir_all(&into).unwrap();
    let locations = ampoule_data::Locations::at(home.clone(), home.clone());
    let digest = ampoule_policy::base_image_digest(std::env::consts::ARCH)
        .expect("an image is pinned for this machine");
    std::fs::create_dir_all(locations.image_dir(&digest).unwrap()).unwrap();
    let store = std::sync::Arc::new(ampoule_testkit::FakeSecretStore::default());
    let secrets = ampoule_vm::Secrets::new(locations, store);
    let vm = ampoule_vm::Vm::new(
        secrets,
        home.join("no-runner"),
        Arc::new(AtomicBool::new(false)),
    );
    let err = VmInstallWorld::new(vm, Duration::from_secs(5))
        .install(&plan(&["true"], &[]), &into)
        .unwrap_err();
    assert!(matches!(err, InstallError::Unavailable { .. }), "{err:?}");
    let locations = ampoule_data::Locations::at(home.clone(), home);
    assert!(matches!(
        locations.workspace_of(&into),
        Err(ampoule_data::DataError::NoWorkspace { .. })
    ));
}

/// A case-sensitive APFS volume, from a sparse disk image of the test's own, mounted in a temporary
/// folder and detached when dropped. macOS only: elsewhere a folder tells names apart already.
#[cfg(target_os = "macos")]
struct CaseSensitiveVolume {
    _dir: tempfile::TempDir,
    mount: PathBuf,
}

#[cfg(target_os = "macos")]
impl CaseSensitiveVolume {
    fn new() -> CaseSensitiveVolume {
        use std::process::Command;
        let dir = folder();
        let image = dir.path().join("volume.sparseimage");
        let mount = dir.path().join("mount");
        let made = Command::new("hdiutil")
            .args(["create", "-quiet", "-size", "4g", "-type", "SPARSE"])
            .args(["-fs", "Case-sensitive APFS", "-volname", "ampoule-test"])
            .arg(&image)
            .status()
            .expect("hdiutil runs");
        assert!(made.success(), "the disk image is made");
        let attached = Command::new("hdiutil")
            .args(["attach", "-quiet", "-nobrowse", "-mountpoint"])
            .arg(&mount)
            .arg(&image)
            .status()
            .expect("hdiutil runs");
        assert!(attached.success(), "the disk image is attached");
        CaseSensitiveVolume { _dir: dir, mount }
    }
}

#[cfg(target_os = "macos")]
impl Drop for CaseSensitiveVolume {
    fn drop(&mut self) {
        let _ = std::process::Command::new("hdiutil")
            .args(["detach", "-quiet", "-force"])
            .arg(&self.mount)
            .status();
    }
}

#[test]
#[ignore = "needs the VM sandbox on this machine, and mounts a disk image"]
#[cfg(target_os = "macos")]
fn names_that_differ_only_in_case_come_back_when_the_folder_tells_them_apart() {
    let volume = CaseSensitiveVolume::new();
    let into = volume.mount.join("into");
    std::fs::create_dir(&into).unwrap();
    world(Duration::from_secs(120))
        .install(
            &plan(
                &[
                    "sh",
                    "-c",
                    "mkdir d D && echo lower > d/x.h && echo upper > D/X.h && echo mixed > d/X.h",
                ],
                &[],
            ),
            &into,
        )
        .expect("installs");
    for (name, text) in [
        ("d/x.h", "lower\n"),
        ("D/X.h", "upper\n"),
        ("d/X.h", "mixed\n"),
    ] {
        assert_eq!(
            std::fs::read_to_string(into.join(name)).unwrap(),
            text,
            "{name}"
        );
    }
    let left: Vec<_> = std::fs::read_dir(&volume.mount)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().contains("ampoule-layer"))
        .collect();
    assert!(left.is_empty(), "the layer's folder stayed: {left:?}");
}

/// The root of a case-sensitive volume, whose folder beside it is on the main volume, which does
/// not tell names apart: refused before anything runs, and nothing is left beside it.
#[test]
#[ignore = "mounts a disk image"]
#[cfg(target_os = "macos")]
fn a_folder_whose_neighbour_ignores_case_while_it_does_not_is_unavailable() {
    let volume = CaseSensitiveVolume::new();
    let err = world(Duration::from_secs(5))
        .install(&plan(&["true"], &[]), &volume.mount)
        .unwrap_err();
    assert!(matches!(err, InstallError::Unavailable { .. }), "{err:?}");
    assert!(!in_a_workspace(&volume.mount), "a workspace was made");
    let parent = volume.mount.parent().unwrap();
    let left: Vec<_> = std::fs::read_dir(parent)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().contains("ampoule-layer"))
        .collect();
    assert!(left.is_empty(), "the layer's folder stayed: {left:?}");
}

/// potion's userland and Python packs, whose names differ only in case (Linux's headers, Python's
/// terminfo), installed by their own installers in the VM into a folder on a case-sensitive volume,
/// and kept by potion's store. Needs the network: Wolfi's repository and GitHub.
#[test]
#[ignore = "needs the release runners, the hypervisor entitlement, and the network"]
#[cfg(target_os = "macos")]
fn potions_userland_and_python_packs_install_in_the_vm_with_every_name() {
    use potion::{install_pack, Installer};
    let volume = CaseSensitiveVolume::new();
    let store = potion_store::FolderStore::new(volume.mount.join("store"));
    let world = world(Duration::from_secs(900));
    let packs: [(&dyn Installer, &str, &str, [&str; 2]); 2] = [
        (
            &potion_apk::ApkInstaller,
            potion_apk::VERSION,
            "userland",
            [
                "usr/include/linux/netfilter/xt_MARK.h",
                "usr/include/linux/netfilter/xt_mark.h",
            ],
        ),
        (
            &potion_python::PythonInstaller,
            "3.13.18",
            "python",
            [
                "python/share/terminfo/E/Eterm",
                "python/share/terminfo/e/eterm",
            ],
        ),
    ];
    for (installer, version, name, both) in packs {
        let scratch = volume.mount.join(name);
        std::fs::create_dir(&scratch).unwrap();
        let pack = install_pack(
            installer,
            &world,
            &store,
            version,
            std::env::consts::ARCH,
            &scratch,
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        for path in both {
            assert!(scratch.join(path).exists(), "{name}: {path} is missing");
        }
        assert!(!in_a_workspace(&scratch), "{name}: a workspace was left");
        potion::Store::check(&store, &pack.digest).expect("the pack is kept whole");
    }
}

/// Rust's, Node's and Go's packs install through the install world on the belljar tier, the core's
/// choice, with Rust's toolchain written into the world's layer whole, and are kept by potion's
/// store. The world has no microVM runner, so nothing runs on the microVM. Needs the network: the
/// projects' download hosts.
#[test]
#[ignore = "needs the release runners, the hypervisor entitlement, and the network"]
#[cfg(target_os = "macos")]
fn rusts_nodes_and_gos_packs_install_on_the_belljar_tier() {
    use potion::{install_pack, Installer};
    let dir = folder();
    let store = potion_store::FolderStore::new(dir.path().join("store"));
    let world = world_with_microvm(
        dir.path().join("no-microvm-runner"),
        Duration::from_secs(1800),
    );
    let packs: [(&dyn Installer, &str, &str, &str); 3] = [
        (
            &potion_rust::RustInstaller,
            "1.100.1",
            "rust",
            "rustup/toolchains",
        ),
        (&potion_node::NodeInstaller, "26.14.0", "node", "bin/node"),
        (&potion_go::GoInstaller, "1.27.4", "go", "go/bin/go"),
    ];
    for (installer, version, name, path) in packs {
        let scratch = dir.path().join(name);
        std::fs::create_dir(&scratch).unwrap();
        let pack = install_pack(
            installer,
            &world,
            &store,
            version,
            std::env::consts::ARCH,
            &scratch,
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(scratch.join(path).exists(), "{name}: {path} is missing");
        assert!(!in_a_workspace(&scratch), "{name}: a workspace was left");
        potion::Store::check(&store, &pack.digest).expect("the pack is kept whole");
    }
}

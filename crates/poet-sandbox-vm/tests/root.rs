//! A world's root and its runner: potion's userland pack is the root, kept already or built by an
//! install world, with no other root to fall back to; a missing runner is `sandbox_unavailable`
//! naming it, and a system without a poet-vm platform is `sandbox_unsupported`.
//! The VM sandbox is composed on Unix systems only.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use poet_sandbox_data::Locations;
use poet_sandbox_policy::Source;
use poet_sandbox_testkit::FakeSecretStore;
use poet_sandbox_vm::{Secrets, Vm};

/// A home with a project that has its workspace.
fn home() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    Locations::at(home.clone(), home.clone())
        .locate_or_create_workspace(&project)
        .unwrap();
    (dir, home, project)
}

fn vm(home: &Path, runner: PathBuf) -> Vm {
    let secrets = Secrets::new(
        Locations::at(home.to_path_buf(), home.to_path_buf()),
        Arc::new(FakeSecretStore::default()),
    );
    Vm::new(secrets, runner, Arc::default())
}

/// A system without a poet-vm platform has no VM sandbox, said before anything is made.
#[test]
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn a_system_without_a_vm_platform_is_sandbox_unsupported() {
    let (_dir, home, project) = home();
    let error = vm(&home, home.join("runner"))
        .prepare(
            &project,
            poet_sandbox_policy::default_file(2),
            &Source::Default,
            &|_| {},
        )
        .err()
        .unwrap();
    assert_eq!(error.code(), "sandbox_unsupported");
}

/// A missing runner is refused before anything is made, naming the file.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_missing_runner_is_sandbox_unavailable_naming_it() {
    let (_dir, home, project) = home();
    let missing = home.join("no-runner");
    let error = vm(&home, missing.clone())
        .prepare(
            &project,
            poet_sandbox_policy::default_file(2),
            &Source::Default,
            &|_| {},
        )
        .err()
        .unwrap();
    assert_eq!(error.code(), "sandbox_unavailable");
    let text = error.to_string();
    assert!(text.contains("--bin poet-sandbox-vm-runner"), "{text}");
    assert!(text.contains("hypervisor.entitlements"), "{text}");
    assert!(text.contains(&missing.display().to_string()), "{text}");
}

/// With no userland pack kept and no install world to build it, there is no root: the run is
/// refused with potion's code, and no other root is taken in its place. An install world's
/// sandbox (`with_install_root`) never asks an install world for the userland, but writes
/// potion's bootstrap root.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn no_userland_pack_is_no_root_and_an_install_root_writes_the_bootstrap() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Counting(Arc<AtomicUsize>);
    impl poet_sandbox_packs::core::InstallWorld for Counting {
        fn install(
            &self,
            _: &poet_sandbox_packs::core::Plan,
            _: &Path,
        ) -> Result<(), poet_sandbox_packs::core::InstallError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(poet_sandbox_packs::core::InstallError::Unavailable {
                detail: "a test's world".into(),
            })
        }
    }

    let (_dir, home, project) = home();
    // The runner's file is there; nothing runs it here.
    let runner = home.join("poet-sandbox-vm-runner");
    fs::write(&runner, b"").unwrap();
    let prepare = |vm: &Vm| {
        vm.prepare(
            &project,
            poet_sandbox_policy::default_file(2),
            &Source::Default,
            &|_| {},
        )
    };

    let error = prepare(&vm(&home, runner.clone())).err().unwrap();
    assert_eq!(error.code(), "toolchain_no_install_world", "{error}");

    // An install world's sandbox with no userland kept writes potion's bootstrap root; a fetch that
    // fails stops it as `sandbox_unavailable` with potion's code, and its install world is never
    // asked, so an install never starts another.
    struct Refusing(Arc<AtomicUsize>);
    impl poet_sandbox_packs::bootstrap::Fetch for Refusing {
        fn fetch(&self, _: &str) -> Result<Vec<u8>, poet_sandbox_packs::bootstrap::FetchFailed> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(poet_sandbox_packs::bootstrap::FetchFailed {
                detail: "a test's fetch".into(),
            })
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let fetches = Arc::new(AtomicUsize::new(0));
    let install = vm(&home, runner)
        .with_install_world(Box::new(Counting(calls.clone())))
        .with_install_root()
        .with_bootstrap_fetch(Box::new(Refusing(fetches.clone())));
    let error = prepare(&install)
        .err()
        .expect("no bootstrap root without its packages");
    assert_eq!(error.code(), "sandbox_unavailable", "{error}");
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "the first package fails");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the install world is not asked"
    );
}

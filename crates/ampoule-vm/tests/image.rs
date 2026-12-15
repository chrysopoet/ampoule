//! The image a run is given: a policy that names an image this build does not pin, on a
//! machine that does not have it, is `sandbox_unavailable`, and says which image the build pins;
//! and the microVM's runner, needed only when the core takes the microVM.
//! The VM sandbox is composed on Unix systems only.

#![cfg(unix)]

use std::fs;
use std::sync::Arc;

use ampoule_data::Locations;
use ampoule_policy::{PolicyFile, Source};
use ampoule_testkit::FakeSecretStore;
use ampoule_vm::{Secrets, Vm};

#[test]
fn a_policy_naming_an_image_this_build_does_not_pin_says_which_it_pins() {
    let Some(pinned) = ampoule_policy::base_image_digest(std::env::consts::ARCH) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    let locations = Locations::at(home.clone(), home.clone());
    locations.locate_or_create_workspace(&project).unwrap();
    let secrets = Secrets::new(locations, Arc::new(FakeSecretStore::default()));
    let vm = Vm::new(secrets, home.join("no-runner"), Arc::default());
    let named = "1".repeat(64);
    let file = PolicyFile {
        image_digest: Some(named.clone()),
        ..ampoule_policy::default_file(std::env::consts::ARCH, 2).unwrap()
    };
    let error = vm
        .prepare(
            &project,
            file,
            &Source::Default,
            ampoule_sandbox::TierChoice::Auto,
            &|_| {},
        )
        .err()
        .unwrap();
    assert_eq!(error.code(), "sandbox_unavailable");
    let text = error.to_string();
    assert!(text.contains(&named) && text.contains(&pinned), "{text}");
}

/// The microVM's runner is needed only when the core takes the microVM: a missing one does not stop
/// `prepare`, and a request that names the microVM is `sandbox_unavailable` naming it.
#[test]
fn a_missing_microvm_runner_is_refused_only_when_the_microvm_is_chosen() {
    let Some(pinned) = ampoule_policy::base_image_digest(std::env::consts::ARCH) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    let locations = Locations::at(home.clone(), home.clone());
    locations.locate_or_create_workspace(&project).unwrap();
    fs::create_dir_all(locations.image_dir(&pinned).unwrap()).unwrap();
    let secrets = Secrets::new(locations, Arc::new(FakeSecretStore::default()));
    let missing = home.join("no-runner");
    let vm = Vm::new(secrets, missing.clone(), Arc::default());
    let file = ampoule_policy::default_file(std::env::consts::ARCH, 2).unwrap();
    let prepared = vm
        .prepare(
            &project,
            file,
            &Source::Default,
            ampoule_sandbox::TierChoice::Only(ampoule_sandbox::Tier::MicroVm),
            &|_| {},
        )
        .expect("prepare needs no runner");
    let error = vm.open(prepared).err().unwrap();
    assert_eq!(error.code(), "sandbox_unavailable");
    assert!(
        error.to_string().contains(&missing.display().to_string()),
        "{error}"
    );
}

/// Where the belljar tier is offered, a world's root is potion's userland pack only when this
/// machine keeps it or an install world can build it: with neither, the guest image stays the
/// root; and an install world's sandbox (`with_install_root`) never asks an install world for the
/// userland, but writes potion's bootstrap root.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn the_guest_image_is_the_root_with_no_userland_pack_and_an_install_root_writes_the_bootstrap() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Counting(Arc<AtomicUsize>);
    impl potion::InstallWorld for Counting {
        fn install(
            &self,
            _: &potion::Plan,
            _: &std::path::Path,
        ) -> Result<(), potion::InstallError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(potion::InstallError::Unavailable {
                detail: "a test's world".into(),
            })
        }
    }

    let Some(pinned) = ampoule_policy::base_image_digest(std::env::consts::ARCH) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    let locations = Locations::at(home.clone(), home.clone());
    locations.locate_or_create_workspace(&project).unwrap();
    fs::create_dir_all(locations.image_dir(&pinned).unwrap()).unwrap();
    // The belljar tier is offered while its runner's file is there; nothing runs it here.
    let runner = home.join("ampoule-belljar-runner");
    fs::write(&runner, b"").unwrap();
    let vm = |install: Option<Arc<AtomicUsize>>| {
        let secrets = Secrets::new(
            Locations::at(home.clone(), home.clone()),
            Arc::new(FakeSecretStore::default()),
        );
        let vm =
            Vm::new(secrets, home.join("no-runner"), Arc::default()).with_belljar_runner(&runner);
        match install {
            Some(calls) => vm.with_install_world(Box::new(Counting(calls))),
            None => vm,
        }
    };
    let prepare = |vm: &Vm| {
        vm.prepare(
            &project,
            ampoule_policy::default_file(std::env::consts::ARCH, 2).unwrap(),
            &Source::Default,
            ampoule_sandbox::TierChoice::Auto,
            &|_| {},
        )
        .expect("prepare")
    };

    let prepared = prepare(&vm(None));
    assert!(
        prepared.request().root_image.is_none(),
        "no pack and no install world"
    );

    // An install world's sandbox with no userland kept writes potion's bootstrap root; a fetch that
    // fails stops it as `sandbox_unavailable` with potion's code, and its install world is never
    // asked, so an install never starts another.
    struct Refusing(Arc<AtomicUsize>);
    impl ampoule_potion::bootstrap::Fetch for Refusing {
        fn fetch(&self, _: &str) -> Result<Vec<u8>, ampoule_potion::bootstrap::FetchFailed> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(ampoule_potion::bootstrap::FetchFailed {
                detail: "a test's fetch".into(),
            })
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let fetches = Arc::new(AtomicUsize::new(0));
    let install = vm(Some(calls.clone()))
        .with_install_root()
        .with_bootstrap_fetch(Box::new(Refusing(fetches.clone())));
    let error = install
        .prepare(
            &project,
            ampoule_policy::default_file(std::env::consts::ARCH, 2).unwrap(),
            &Source::Default,
            ampoule_sandbox::TierChoice::Auto,
            &|_| {},
        )
        .err()
        .expect("no bootstrap root without its packages");
    assert_eq!(error.code(), "sandbox_unavailable", "{error}");
    assert!(error.to_string().contains("bootstrap"), "{error}");
    assert_eq!(fetches.load(Ordering::SeqCst), 1, "the first package fails");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the install world is not asked"
    );
}

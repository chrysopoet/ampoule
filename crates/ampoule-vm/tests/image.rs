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
/// root; and a VM sandbox that roots its worlds in the guest image (`with_image_root`, as potion's
/// install world does) never asks its install world for the userland.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn the_guest_image_is_the_root_with_no_userland_pack_or_when_the_image_root_is_asked_for() {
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

    let calls = Arc::new(AtomicUsize::new(0));
    let prepared = prepare(&vm(Some(calls.clone())).with_image_root());
    assert!(
        prepared.request().root_image.is_none(),
        "the image root asked for"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the install world is not asked"
    );
}

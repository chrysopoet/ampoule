//! The image a run is given (ADR 0069): a policy that names an image this build does not pin, on a
//! machine that does not have it, is `sandbox_unavailable`, and says which image the build pins.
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
        .prepare(&project, file, &Source::Default, &|_| {})
        .err()
        .unwrap();
    assert_eq!(error.code(), "sandbox_unavailable");
    let text = error.to_string();
    assert!(text.contains(&named) && text.contains(&pinned), "{text}");
}

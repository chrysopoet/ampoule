#![cfg(unix)]
//! A product keeps a workspace's secret and the user's receipt key through `poet-sandbox-vm` alone, with
//! the secret store it composes, here the fake one: the secret reaches the policy's
//! rules, and a receipt signed with the key verifies.

use std::fs;
use std::sync::Arc;

use poet_sandbox_data::Locations;
use poet_sandbox_policy::{Context, Policy, PolicyFile};
use poet_sandbox_testkit::FakeSecretStore;
use poet_sandbox_vm::Secrets;

#[test]
fn a_product_keeps_a_secret_and_signs_with_the_kept_key() {
    let scratch = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(scratch.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    let locations = Locations::at(home.clone(), home.clone());
    let (workspace, _) = locations.locate_or_create_workspace(&project).unwrap();
    let store = FakeSecretStore::default();
    let secrets = Secrets::new(locations, Arc::new(store.clone()));

    secrets.write(&project, "TOKEN", b"s3cret").unwrap();
    let file = PolicyFile {
        network: poet_sandbox_policy::parse(
            "memory_mib = 1\ncpus = 1\nhosts = [\"api.example.com\"]\n\
             [[secrets]]\nname = \"TOKEN\"\nhosts = [\"api.example.com\"]\n",
        )
        .unwrap()
        .network,
        ..poet_sandbox_policy::default_file(2)
    };
    let read = |name: &str| {
        secrets
            .read(&workspace, name)
            .map_err(|error| error.to_string())
    };
    let policy = Policy::from_file(
        file,
        &Context {
            home: &home,
            secret: &read,
        },
    )
    .unwrap();
    assert!(!format!("{:?}", policy.rules).contains("s3cret"));

    let key = secrets.receipt_key().unwrap();
    let receipt = serde_json::json!({
        "commands": [],
        "decisions": poet_sandbox_receipt::boundary_log(&[], &key).unwrap(),
    });
    let document =
        serde_json::json!({"receipt": receipt, "signature": key.sign(&receipt).unwrap()});
    let verified = poet_sandbox_receipt::verify(&document).unwrap();
    assert_eq!(verified.public_key, key.public_key());
    // The secret and the key are in the store, and nowhere in the home.
    assert_eq!(store.accounts().len(), 2);
}

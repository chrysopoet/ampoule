//! Another product names no image (ADR 0069): its own policy text and the first policy ampoule
//! writes leave `image_digest` out, and the policy a run is given carries the digest of the image
//! this build of ampoule pins, so a rebuilt image costs the product no edit.

use std::fs;
use std::path::Path;

fn no_secret(_: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(None)
}

#[test]
fn a_product_names_no_image_and_runs_the_one_ampoule_pins() {
    let pinned = ampoule_policy::base_image_digest(std::env::consts::ARCH);
    let context = ampoule_policy::Context {
        home: Path::new("/home/u"),
        secret: &no_secret,
    };

    // The product's own policy text.
    let file = ampoule_policy::parse("memory_mib = 512\ncpus = 2\n").unwrap();
    let policy = ampoule_policy::Policy::from_file(file, &context);
    match &pinned {
        Some(digest) => assert_eq!(&policy.unwrap().image_digest, digest),
        None => assert_eq!(
            policy.unwrap_err().code(),
            ampoule_sandbox::ErrorCode::SandboxUnsupported
        ),
    }

    // The first policy ampoule writes for the product's user.
    let Some(digest) = pinned else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.toml");
    ampoule_vm::init_policy(&path, dir.path()).unwrap();
    let file = ampoule_policy::parse(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(file.image_digest, None);
    let policy = ampoule_policy::Policy::from_file(file, &context).unwrap();
    assert_eq!(policy.image_digest, digest);
}

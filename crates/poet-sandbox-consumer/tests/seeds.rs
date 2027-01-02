#![cfg(unix)]
//! A session with a seed, through poet-sandbox's libraries alone: the receipt names the seed, a change
//! at its path is set aside, never applied and never kept. The copy is the real
//! layer adapter; the machine is the fake.

use std::fs;

use poet_sandbox::{
    Change, EgressRules, ErrorCode, GuestCommand, GuestExit, Request, Sandbox, Seed,
};
use poet_sandbox_clone::LayerCloner;
use poet_sandbox_testkit::{FakeEgress, FakeMachine};

/// Where the fake guest sees the layer's upper folder: the sandbox's layer share and its `upper`.
const UPPER: &str = "/.poet-sandbox/layer/upper";

fn request(project: &std::path::Path, seeds: Vec<Seed>) -> Request {
    Request {
        source: project.to_path_buf(),
        grants: vec![],
        rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
        memory_mib: 256,
        cpus: 1,
        review: vec![],
        skip: vec![],
        skip_ignored: false,
        toolchains: vec![],
        ports: vec![],
        proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
        sockets: vec![],
        root_image: poet_sandbox::RootImage {
            image: std::path::PathBuf::from("/root.img"),
            image_digest: "ab".repeat(32),
        },
        terminal: false,
        layer: true,
        seeds,
    }
}

fn write(path: &str, text: &str) -> GuestCommand {
    GuestCommand::new(["write", path, text])
}

/// The receipt names each seed by its path and digest. What the guest writes at a seed's path is
/// set aside from the review and is not applied, even when asked for; what it writes beside it is
/// applied. A seeded copy is kept without what lies at the seed's path.
#[test]
fn the_receipt_names_each_seed() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("notes.txt"), "before").unwrap();
    let image = dir.path().join("seed.img");
    fs::write(&image, "an image the fake machine never reads").unwrap();
    let digest = "cd".repeat(32);
    let seeds = vec![Seed {
        path: "target".to_string(),
        digest: digest.clone(),
        image,
    }];
    let cloner = LayerCloner::new(dir.path().join("copies")).with_kept(dir.path().join("kept"));
    let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
    let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
    let mut session = sandbox.open(request(&project, seeds)).unwrap();
    for (path, text) in [("target", "built"), ("new.txt", "kept")] {
        let command = write(&format!("{UPPER}/{path}"), text);
        let outcome = session.exec(command).unwrap();
        assert_eq!(outcome.exit, GuestExit::Code(0), "{path}");
    }
    let run = session.finish().unwrap();

    let named: Vec<(String, String)> = run
        .receipt
        .seeds
        .iter()
        .map(|seed| (seed.path.clone(), seed.digest.clone()))
        .collect();
    assert_eq!(named, [("target".to_string(), digest)]);
    assert_eq!(run.receipt.changeset.added, [Change::file("new.txt")]);
    assert_eq!(run.ignored.added, [Change::file("target")]);

    // Everything the copy holds, seed included, is asked for: only the change beside it is applied.
    let listed = run.workspace.list().unwrap();
    run.workspace.apply(&listed).unwrap();
    assert_eq!(fs::read_to_string(project.join("new.txt")).unwrap(), "kept");
    assert!(!project.join("target").exists());

    // A kept copy holds nothing of the seed's path, so no later patch or apply can reach it.
    run.workspace.keep().unwrap();
    let left = run.workspace.list().unwrap();
    let paths: Vec<_> = left.changeset.paths().collect();
    assert!(!paths.iter().any(|p| p.starts_with("target")), "{paths:?}");
    assert!(!run.workspace.patch().unwrap_or_default().contains("target"));
}

/// A seed at a path the project folder shows the guest is refused before any copy is made, and
/// nothing is left behind.
#[test]
fn a_seed_at_a_path_the_guest_is_shown_is_refused_and_leaves_no_copy() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(project.join("target")).unwrap();
    let image = dir.path().join("seed.img");
    fs::write(&image, "an image").unwrap();
    let copies = dir.path().join("copies");
    let cloner = LayerCloner::new(&copies);
    let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
    let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
    let seeds = vec![Seed {
        path: "target".to_string(),
        digest: "cd".repeat(32),
        image,
    }];
    let error = sandbox.open(request(&project, seeds)).err().unwrap();
    assert_eq!(error.code(), ErrorCode::SeedPathShown);
    let left = fs::read_dir(&copies).map(|dir| dir.count()).unwrap_or(0);
    assert_eq!(left, 0, "no copy is left");
}

//! A world over a folder that shows more than an image holds is refused before a runner starts, so
//! these tests need no hypervisor and no runner.

#![cfg(unix)]

use std::fs;
use std::path::Path;

use poet_proc_process::System;
use poet_sandbox::{Access, Error, ErrorCode, Grant, Hide, Machine, Overlay, World};
use poet_sandbox_engine::PoetVmMachine;

const LIMIT: u64 = 16 << 30;

/// A sparse file of `bytes`: it holds no data on the disk.
fn sparse(path: &Path, bytes: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create(path).unwrap().set_len(bytes).unwrap();
}

/// A world over `lower`, with the hiding it is given.
fn world(lower: &Path, hide: Hide) -> World {
    World {
        root_image: None,
        image: lower.to_path_buf(),
        image_digest: "0".repeat(64),
        grants: vec![Grant {
            host: lower.to_path_buf(),
            guest: "/.poet-sandbox/lower".into(),
            access: Access::ReadOnly,
        }],
        memory_mib: 512,
        cpus: 1,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
        overlay: Some(Overlay {
            target: "/work".into(),
            lower: "/.poet-sandbox/lower".into(),
            upper: "/.poet-sandbox/layer/upper".into(),
            work: "/.poet-sandbox/layer/work".into(),
            hide,
            seeds: vec![],
        }),
        disks: vec![],
    }
}

fn boot(world: &World) -> Result<(), Error> {
    // The runner is never started when the folder is refused, so a missing one shows a world
    // that was let through.
    let machine = PoetVmMachine::new(Box::<System>::default(), "/nonexistent/runner");
    machine.boot(world).map(|_| ())
}

#[test]
fn a_folder_past_the_image_names_what_to_skip_and_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    sparse(&dir.path().join("repos/a/big.bin"), LIMIT);
    sparse(&dir.path().join("repos/b/big.bin"), 1 << 20);
    sparse(&dir.path().join("src/lib.rs"), 10);
    let error = boot(&world(dir.path(), Hide::default())).unwrap_err();
    assert_eq!(error.code(), ErrorCode::WorkspaceTooLarge);
    let Error::WorkspaceTooLarge {
        shown,
        limit,
        largest,
    } = error
    else {
        unreachable!()
    };
    assert_eq!(limit, LIMIT);
    assert!(shown > LIMIT);
    assert_eq!(largest[0].0, Path::new("repos"));
    assert_eq!(largest[0].1, LIMIT + (1 << 20));
}

#[test]
fn a_skipped_folder_is_not_counted() {
    let dir = tempfile::tempdir().unwrap();
    sparse(&dir.path().join("repos/a/big.bin"), LIMIT);
    sparse(&dir.path().join("src/lib.rs"), 10);
    let hide = Hide {
        review: vec![],
        skip: vec!["repos/".into()],
        skip_ignored: false,
    };
    // Past the check, the runner is missing: that is the error of a world let through.
    let error = boot(&world(dir.path(), hide)).unwrap_err();
    assert_eq!(error.code(), ErrorCode::SandboxUnavailable);
}

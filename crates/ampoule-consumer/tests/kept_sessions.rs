#![cfg(unix)]
//! A product's agent loop over a kept copy, through ampoule's libraries alone:
//! changes applied from another thread while a command runs, a discard refused while the session
//! holds the copy, and a copy kept and a later session on it. The copy is the real adapter; the
//! machine is the fake, which runs a few made-up programs.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use ampoule_clone::{DiskCloner, DiskKept};
use ampoule_image::{tree_digest, TreeImages};
use ampoule_sandbox::{
    Change, Changeset, Conflicts, EgressRules, ErrorCode, GuestCommand, GuestExit, KeptCopies,
    PolicyProblem, Request, Sandbox,
};
use ampoule_testkit::{FakeEgress, FakeMachine};

struct Place {
    _dir: tempfile::TempDir,
    project: PathBuf,
    image: PathBuf,
    copies: PathBuf,
    kept: PathBuf,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let image = dir.path().join("image");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(image.join("etc")).unwrap();
    fs::write(image.join("etc/os-release"), "a test image").unwrap();
    fs::write(project.join("notes.txt"), "before").unwrap();
    Place {
        copies: dir.path().join("copies"),
        kept: dir.path().join("kept"),
        _dir: dir,
        project,
        image,
    }
}

fn request(place: &Place) -> Request {
    Request {
        source: place.project.clone(),
        image: place.image.clone(),
        image_digest: tree_digest(&place.image).unwrap(),
        grants: vec![],
        rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
        memory_mib: 256,
        cpus: 1,
        review: vec![],
        toolchains: vec![],
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        sockets: vec![],
        tier: ampoule_sandbox::TierChoice::Auto,
        root_image: None,
        terminal: false,
        layer: false,
    }
}

fn command(args: &[&str]) -> GuestCommand {
    GuestCommand::new(args.iter().copied())
}

/// While a command runs, another thread applies a change to the project through the session's
/// handle, and tries to discard one: the apply is made, the discard is refused with `kept_copy_busy`
///. The receipt says what was applied, and nothing was discarded.
#[test]
fn changes_are_applied_from_another_thread_while_a_command_runs_and_a_discard_waits() {
    let place = place();
    let cloner = DiskCloner::new(&place.copies).with_kept(&place.kept);
    let kept = DiskKept::new(&place.kept);
    let id = {
        let mut copy = ampoule_sandbox::Cloner::clone_workspace(&cloner, &place.project).unwrap();
        copy.keep().unwrap()
    };
    let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &TreeImages,
        ampoule_testkit::FAKE_BUILD,
    );
    let mut session = sandbox.open_kept(&kept, &id, request(&place)).unwrap();
    assert_eq!(
        session
            .exec(command(&["write", "/work/done.txt", "done"]))
            .unwrap()
            .exit,
        GuestExit::Code(0)
    );
    session
        .exec(command(&["write", "/work/notes.txt", "draft"]))
        .unwrap();
    let changes = session.changes().unwrap();
    let reviewer = std::thread::spawn(move || {
        let listed = changes.list().unwrap();
        let done = Changeset {
            added: vec![Change::file("done.txt")],
            ..Changeset::default()
        };
        changes.apply(&listed.only(&done)).unwrap();
        changes
            .discard(
                &Changeset {
                    changed: vec![Change::file("notes.txt")],
                    ..Changeset::default()
                },
                Conflicts::Take,
            )
            .err()
            .map(|error| error.code())
    });
    let mut late = command(&["late", "/work/late.txt", "300"]);
    late.timeout = Some(Duration::from_secs(10));
    session.exec(late).unwrap();
    assert_eq!(
        reviewer.join().unwrap(),
        Some(ErrorCode::KeptCopyBusy),
        "a discard while the session runs is refused"
    );
    assert_eq!(
        fs::read_to_string(place.project.join("done.txt")).unwrap(),
        "done"
    );
    assert_eq!(
        fs::read_to_string(place.project.join("notes.txt")).unwrap(),
        "before"
    );
    let run = session.finish().unwrap();
    assert_eq!(run.receipt.applied, [Change::file("done.txt")]);
    assert!(run.receipt.discarded.is_empty());
    assert_eq!(run.receipt.changeset.added, [Change::file("late.txt")]);
    // The session has ended, so the copy is no longer held: a caller discards it while the run lives
    //.
    let mut after = kept.open(&id).unwrap();
    after
        .discard(
            &Changeset {
                added: vec![Change::file("late.txt")],
                ..Changeset::default()
            },
            Conflicts::Take,
        )
        .unwrap();
    assert!(!after.root().join("late.txt").exists());
}

/// A copy kept after its session survives it; a later session opens on it and sees what the first
/// wrote, applied or not. A second session on it is refused while one runs, and a request for
/// another source is refused.
#[test]
fn a_kept_copy_is_opened_by_a_later_session_that_sees_the_earlier_changes() {
    let place = place();
    let cloner = DiskCloner::new(&place.copies).with_kept(&place.kept);
    let kept = DiskKept::new(&place.kept);
    let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &TreeImages,
        ampoule_testkit::FAKE_BUILD,
    );
    let mut session = sandbox.open(request(&place)).unwrap();
    session
        .exec(command(&["write", "/work/first.txt", "one"]))
        .unwrap();
    let run = session.finish().unwrap();
    let id = run.keep().unwrap();
    drop(run);

    let mut later = sandbox.open_kept(&kept, &id, request(&place)).unwrap();
    let outcome = later.exec(command(&["cat", "/work/first.txt"])).unwrap();
    assert_eq!(outcome.stdout, b"one");
    let busy = sandbox.open_kept(&kept, &id, request(&place));
    assert_eq!(busy.err().map(|e| e.code()), Some(ErrorCode::KeptCopyBusy));
    later
        .exec(command(&["write", "/work/second.txt", "two"]))
        .unwrap();
    let mut run = later.finish().unwrap();
    assert_eq!(
        run.receipt.changeset.added,
        [Change::file("first.txt"), Change::file("second.txt")]
    );
    run.apply().unwrap();
    assert!(place.project.join("first.txt").exists() && place.project.join("second.txt").exists());

    let mut other = request(&place);
    other.source = place.image.clone();
    match sandbox.open_kept(&kept, &id, other) {
        Err(ampoule_sandbox::Error::PolicyInvalid(PolicyProblem::KeptSourceDiffers(_))) => {}
        result => panic!("{:?}", result.map(|_| ())),
    }
}

/// A session opens a kept copy as it was left: a change the project folder received
/// after the copy was made is not taken in, and the session's command reads the copy's version.
#[test]
fn a_session_opens_a_kept_copy_as_it_was_left_and_takes_in_no_project_change() {
    let place = place();
    let cloner = DiskCloner::new(&place.copies).with_kept(&place.kept);
    let kept = DiskKept::new(&place.kept);
    let mut workspace = ampoule_sandbox::Cloner::clone_workspace(&cloner, &place.project).unwrap();
    let id = workspace.keep().unwrap();
    drop(workspace);
    fs::write(place.project.join("notes.txt"), "after").unwrap();

    let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &TreeImages,
        ampoule_testkit::FAKE_BUILD,
    );
    let mut session = sandbox.open_kept(&kept, &id, request(&place)).unwrap();
    let outcome = session.exec(command(&["cat", "/work/notes.txt"])).unwrap();
    assert_eq!(outcome.stdout, b"before");
    session.finish().unwrap();
}

/// A host socket in a request is checked before anything starts, and a granted one is named in the
/// receipt.
#[test]
fn a_host_socket_is_checked_before_anything_starts_and_named_in_the_receipt() {
    use ampoule_sandbox::HostSocket;
    let place = place();
    let cloner = DiskCloner::new(&place.copies);
    let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &TreeImages,
        ampoule_testkit::FAKE_BUILD,
    );
    let with = |path: &str, port: u16, ports: Vec<u16>| {
        let mut ask = request(&place);
        ask.ports = ports;
        ask.sockets = vec![HostSocket {
            path: PathBuf::from(path),
            port,
        }];
        ask
    };
    for (path, port, ports) in [
        ("/tmp/a.sock", 0, vec![]),
        ("/tmp/a.sock", ampoule_sandbox::DEFAULT_PROXY_PORT, vec![]),
        ("/tmp/a.sock", 5432, vec![5432]),
    ] {
        match sandbox.open(with(path, port, ports)) {
            Err(ampoule_sandbox::Error::PolicyInvalid(PolicyProblem::BadPort(_))) => {}
            result => panic!("{port}: {:?}", result.map(|_| ())),
        }
    }
    match sandbox.open(with("run/a.sock", 7000, vec![])) {
        Err(ampoule_sandbox::Error::PolicyInvalid(PolicyProblem::BadSocketPath(_))) => {}
        result => panic!("{:?}", result.map(|_| ())),
    }
    let long = format!("/{}/a.sock", "x".repeat(200));
    let refused = sandbox.open(with(&long, 7000, vec![]));
    assert_eq!(
        refused.err().map(|e| e.code()),
        Some(ErrorCode::SocketPathTooLong)
    );
    assert_eq!(
        fs::read_dir(&place.copies).map(|d| d.count()).unwrap_or(0),
        0,
        "nothing was copied"
    );

    let session = sandbox
        .open(with("/tmp/service.sock", 7000, vec![]))
        .unwrap();
    let run = session.finish().unwrap();
    assert_eq!(
        run.receipt.sockets,
        [HostSocket {
            path: PathBuf::from("/tmp/service.sock"),
            port: 7000
        }]
    );
}

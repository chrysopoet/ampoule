//! A product's agent loop over a kept copy (ADR 0053), through ampoule's libraries alone: changes
//! applied and reverted from another thread while a command runs, a copy kept and a later session
//! on it, and two forks synced at each command. The copy is the real adapter; the machine is the
//! fake, which runs a few made-up programs.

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
    }
}

fn command(args: &[&str]) -> GuestCommand {
    GuestCommand::new(args.iter().copied())
}

/// While a command runs, another thread lists, applies and reverts through the session's handle;
/// the receipt says what was applied and reverted during the session.
#[test]
fn changes_are_applied_and_reverted_from_another_thread_while_a_command_runs() {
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
    let mut session = sandbox.open(request(&place)).unwrap();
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
            .revert(
                &Changeset {
                    changed: vec![Change::file("notes.txt")],
                    ..Changeset::default()
                },
                Conflicts::Take,
            )
            .unwrap();
    });
    let mut late = command(&["late", "/work/late.txt", "300"]);
    late.timeout = Some(Duration::from_secs(10));
    session.exec(late).unwrap();
    reviewer.join().unwrap();
    assert_eq!(
        fs::read_to_string(place.project.join("done.txt")).unwrap(),
        "done"
    );
    assert_eq!(
        fs::read_to_string(place.project.join("notes.txt")).unwrap(),
        "before"
    );
    assert!(
        machine.scripts.lock().unwrap().is_empty(),
        "nothing to forget before the next command"
    );
    session.exec(command(&["exit", "0"])).unwrap();
    assert_eq!(
        machine.scripts.lock().unwrap().len(),
        1,
        "the guest forgets its cache once, before the command after the revert (ADR 0057)"
    );
    session.exec(command(&["exit", "0"])).unwrap();
    assert_eq!(machine.scripts.lock().unwrap().len(), 1, "and not again");
    let run = session.finish().unwrap();
    assert_eq!(run.receipt.applied, [Change::file("done.txt")]);
    assert_eq!(run.receipt.reverted, [Change::file("notes.txt")]);
    assert_eq!(run.receipt.changeset.added, [Change::file("late.txt")]);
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

    let mut later = sandbox
        .open_kept(&kept, &id, request(&place), false)
        .unwrap();
    let outcome = later.exec(command(&["cat", "/work/first.txt"])).unwrap();
    assert_eq!(outcome.stdout, b"one");
    let busy = sandbox.open_kept(&kept, &id, request(&place), false);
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

    match sandbox.open_kept(&kept, &id, request(&place), true) {
        Err(ampoule_sandbox::Error::PolicyInvalid(PolicyProblem::SyncWithoutParent(_))) => {}
        result => panic!("{:?}", result.map(|_| ())),
    }
    let mut other = request(&place);
    other.source = place.image.clone();
    match sandbox.open_kept(&kept, &id, other, false) {
        Err(ampoule_sandbox::Error::PolicyInvalid(PolicyProblem::KeptSourceDiffers(_))) => {}
        result => panic!("{:?}", result.map(|_| ())),
    }
}

/// Two agents on two forks of one kept copy, synced at each command, each in a thread of its own
/// as a product runs them: each sees the other's published work at its next command, and a conflict
/// is reported in the outcome and never written over.
#[test]
fn two_forks_in_synced_sessions_share_work_and_never_overwrite_it() {
    use std::sync::mpsc;

    let place = place();
    let cloner = DiskCloner::new(&place.copies).with_kept(&place.kept);
    let kept = DiskKept::new(&place.kept);
    let mut workspace = ampoule_sandbox::Cloner::clone_workspace(&cloner, &place.project).unwrap();
    let parent = workspace.keep().unwrap();
    drop(workspace);
    let (a, b) = (kept.fork(&parent).unwrap(), kept.fork(&parent).unwrap());
    let parent_root = kept.open(&parent).unwrap().root().to_path_buf();
    let fork_request = || {
        let mut ask = request(&place);
        ask.source = parent_root.clone();
        ask
    };

    let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &TreeImages,
        ampoule_testkit::FAKE_BUILD,
    );
    let mut first = sandbox.open_kept(&kept, &a, fork_request(), true).unwrap();
    let wrote = first
        .exec(command(&["write", "/work/notes.txt", "a's"]))
        .unwrap();
    let sync = wrote.sync.expect("a synced command reports");
    assert_eq!(sync.published.changed, [Change::file("notes.txt")]);
    assert_eq!(
        fs::read_to_string(parent_root.join("notes.txt")).unwrap(),
        "a's"
    );

    let (ready_tx, ready) = mpsc::channel();
    let second_request = fork_request();
    let (copies, kept_base) = (place.copies.clone(), place.kept.clone());
    let second = std::thread::spawn(move || {
        let cloner = DiskCloner::new(&copies).with_kept(&kept_base);
        let kept = DiskKept::new(&kept_base);
        let (machine, egress) = (FakeMachine::default(), FakeEgress::default());
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let mut second = sandbox.open_kept(&kept, &b, second_request, true).unwrap();
        let read = second.exec(command(&["cat", "/work/notes.txt"])).unwrap();
        // Both change one file before either publishes: this one publishes second.
        ready_tx.send(()).unwrap();
        let mut slow = command(&["late", "/work/shared.txt", "300"]);
        slow.timeout = Some(Duration::from_secs(10));
        let racing = second.exec(slow).unwrap();
        let run = second.finish().unwrap();
        (read, racing, run.receipt)
    });
    ready.recv().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    first
        .exec(command(&["write", "/work/shared.txt", "a's"]))
        .unwrap();
    let (read, racing, receipt) = second.join().unwrap();
    assert_eq!(
        read.stdout, b"a's",
        "the other fork's work, taken in before the command"
    );
    let sync = racing.sync.unwrap();
    assert_eq!(sync.conflicts, [PathBuf::from("shared.txt")]);
    assert!(sync.published.is_empty());
    assert_eq!(
        fs::read_to_string(parent_root.join("shared.txt")).unwrap(),
        "a's"
    );
    assert_eq!(
        receipt.commands.last().unwrap().conflicts,
        [PathBuf::from("shared.txt")]
    );
    assert_eq!(
        fs::read_to_string(place.project.join("notes.txt")).unwrap(),
        "before",
        "nothing reaches the caller's folder until the parent is applied"
    );
    first.finish().unwrap();
}

/// A host socket in a request is checked before anything starts, and a granted one is named in the
/// receipt (ADR 0054).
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

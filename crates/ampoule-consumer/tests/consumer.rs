//! ampoule used as another product would use it: through its library crates only, never its
//! command. A product runs a command in a copy and applies what it changed, opens a relay, runs a
//! command in the VM sandbox with a fake machine, and starts a program in the native sandbox.

#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use sequester::{Program, Start};
#[cfg(unix)]
use sequester_process::System;

#[cfg(unix)]
fn shell(script: &str) -> Start {
    Start::new("sh").args(["-c", script])
}

/// What a product does with a workspace: copy the caller's folder, run a command in the copy, read
/// what it changed, and apply it. Here the command runs on the host, in the copy.
#[cfg(unix)]
#[test]
fn a_command_runs_in_a_copy_and_what_it_changed_is_read_and_applied() {
    use ampoule_clone::DiskCloner;
    use ampoule_sandbox::Cloner;

    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("project");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("notes.txt"), "before").unwrap();
    std::fs::write(source.join("old.txt"), "old").unwrap();

    let mut workspace = DiskCloner::new(scratch.path().join("copies"))
        .clone_workspace(&source)
        .unwrap();
    let edit =
        shell("echo after > notes.txt; echo new > added.txt; rm old.txt").dir(workspace.root());
    let execution = System::default()
        .execute(&edit, Some(Duration::from_secs(20)))
        .unwrap();
    assert_eq!(execution.code, Some(0));

    let changes = workspace.changes().unwrap();
    assert_eq!(changes.added, [ampoule_sandbox::Change::file("added.txt")]);
    assert_eq!(
        changes.changed,
        [ampoule_sandbox::Change::file("notes.txt")]
    );
    assert_eq!(changes.deleted, [ampoule_sandbox::Change::file("old.txt")]);
    assert_eq!(
        std::fs::read_to_string(source.join("notes.txt")).unwrap(),
        "before"
    );

    let listed = workspace.list().unwrap();
    workspace.apply(&listed).unwrap();
    assert_eq!(
        std::fs::read_to_string(source.join("notes.txt")).unwrap(),
        "after\n"
    );
    assert!(source.join("added.txt").exists() && !source.join("old.txt").exists());
}

/// What a product does with the network of a command: open a relay for its rules, and send a request
/// through it. A host the rules do not allow is refused, and the decision is read back.
#[cfg(unix)]
#[test]
fn a_product_opens_a_relay_and_a_request_to_an_unlisted_host_is_refused() {
    use std::io::{Read, Write};

    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{Egress, EgressRules, Host};

    let scratch = tempfile::tempdir().unwrap();
    let rules = EgressRules::new(
        vec![ampoule_sandbox::HostRule::Name(
            Host::new("allowed.example").unwrap(),
        )],
        vec![],
        vec![],
    )
    .unwrap();
    let relay = RelayEgress::new(scratch.path().join("relays"))
        .open(&rules)
        .unwrap();

    let mut stream = std::os::unix::net::UnixStream::connect(relay.address()).unwrap();
    stream
        .write_all(b"GET /data HTTP/1.1\r\nHost: unlisted.example\r\n\r\n")
        .unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");

    let decisions = relay.close().unwrap();
    assert_eq!(decisions.len(), 1);
    assert!(!decisions[0].allowed);
    assert_eq!(decisions[0].path, "/data");
}

/// What a product does to run a command in a sandbox: one call, or a sandbox session of several
/// commands, then read the receipt, then apply or delete. The copy and the relay are the real adapters; the machine is the fake, which runs a few
/// made-up programs and writes into the granted folders.
#[cfg(unix)]
mod vm_run {
    use std::fs;
    use std::path::{Path, PathBuf};

    use ampoule_clone::DiskCloner;
    use ampoule_image::{tree_digest, TreeImages};
    use ampoule_sandbox::{
        Access, Changeset, EgressRules, Error, ErrorCode, GuestCommand, GuestExit, Host, Request,
        Sandbox,
    };
    use ampoule_testkit::{FakeEgress, FakeMachine};

    /// A scratch place: the project to work on, an image folder, and the folder the copies go in.
    struct Place {
        _dir: tempfile::TempDir,
        project: PathBuf,
        image: PathBuf,
        copies: PathBuf,
    }

    fn place() -> Place {
        let dir = tempfile::tempdir().unwrap();
        let (project, image, copies) = (
            dir.path().join("project"),
            dir.path().join("image"),
            dir.path().join("copies"),
        );
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(image.join("etc")).unwrap();
        fs::write(image.join("etc/os-release"), "a test image").unwrap();
        fs::write(project.join("notes.txt"), "before").unwrap();
        Place {
            _dir: dir,
            project,
            image,
            copies,
        }
    }

    /// A request and its one command, as a test asks for a run.
    struct Ask {
        request: Request,
        command: GuestCommand,
    }

    /// What one run gave: how its command ended, its receipt and its copy.
    struct Ran {
        outcome: ampoule_sandbox::GuestOutcome,
        receipt: ampoule_sandbox::Receipt,
        workspace: ampoule_sandbox::Changes,
    }

    fn run(sandbox: &Sandbox, ask: Ask) -> Result<Ran, Error> {
        let (outcome, run) = sandbox.run(ask.request, ask.command)?;
        Ok(Ran {
            outcome,
            receipt: run.receipt,
            workspace: run.workspace,
        })
    }

    fn world(place: &Place) -> Request {
        Request {
            source: place.project.clone(),
            image: place.image.clone(),
            image_digest: tree_digest(&place.image).unwrap(),
            grants: vec![],
            rules: EgressRules::new(
                vec![ampoule_sandbox::HostRule::Name(
                    Host::new("allowed.example").unwrap(),
                )],
                vec![],
                vec![],
            )
            .unwrap(),
            memory_mib: 256,
            cpus: 1,
            review: vec![],
            toolchains: vec![],
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
        }
    }

    fn request(place: &Place, command: &[&str]) -> Ask {
        Ask {
            request: world(place),
            command: GuestCommand::new(command.iter().copied()),
        }
    }

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
    }

    #[test]
    fn a_command_writes_into_its_copy_and_the_changes_are_applied_to_the_project() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let run = run(
            &sandbox,
            request(&place, &["write", "/work/made.txt", "from the run"]),
        )
        .unwrap();

        assert_eq!(run.outcome.exit, GuestExit::Code(0));
        assert_eq!(
            fs::read_to_string(place.project.join("made.txt")).ok(),
            None,
            "the project is not touched yet"
        );
        assert_eq!(
            run.receipt.changeset.added,
            [ampoule_sandbox::Change::file("made.txt")]
        );
        assert_eq!(run.receipt.image_digest, tree_digest(&place.image).unwrap());
        assert_eq!(run.receipt.grants.len(), 1);
        assert_eq!(run.receipt.grants[0].guest, "/work");
        assert_eq!(run.receipt.grants[0].access, Access::ReadWrite);
        assert_eq!(
            run.receipt.hosts,
            [ampoule_sandbox::HostRule::Name(
                Host::new("allowed.example").unwrap()
            )]
        );
        assert!(run.receipt.decisions.is_empty());
        assert_eq!(run.receipt.checks.interfaces, Vec::<String>::new());

        let listed = run.workspace.list().unwrap().only(&run.receipt.changeset);
        run.workspace.apply(&listed).unwrap();
        assert_eq!(
            fs::read_to_string(place.project.join("made.txt")).unwrap(),
            "from the run"
        );
        assert_eq!(
            run.workspace.list().unwrap().changeset,
            Changeset::default()
        );
    }

    #[test]
    fn a_run_and_a_sandbox_session_report_the_memory_their_world_held() {
        let place = place();
        let usage = ampoule_sandbox::Usage {
            peak_memory: 300 << 20,
            peak_footprint: Some(520 << 20),
            group_peak_memory: None,
            group_peak_footprint: Some(530 << 20),
        };
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine {
                usage,
                ..FakeMachine::default()
            },
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let ask = request(&place, &["write", "/work/a.txt", "a"]);
        let (_, run) = sandbox.run(ask.request, ask.command).unwrap();
        assert_eq!(run.usage, usage, "a run reports what its guest held");

        let mut session = sandbox.open(world(&place)).unwrap();
        session
            .exec(GuestCommand::new(["write", "/work/b.txt", "b"]))
            .unwrap();
        let run = session.finish().unwrap();
        assert_eq!(
            run.usage, usage,
            "a sandbox session reports it at its finish"
        );
    }

    #[test]
    fn deleting_the_run_leaves_the_project_as_it_was_and_removes_the_copy() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let run = run(
            &sandbox,
            request(&place, &["write", "/work/notes.txt", "changed"]),
        )
        .unwrap();
        assert_eq!(
            run.receipt.changeset.changed,
            [ampoule_sandbox::Change::file("notes.txt")]
        );
        run.workspace.delete().unwrap();
        assert_eq!(
            fs::read_to_string(place.project.join("notes.txt")).unwrap(),
            "before"
        );
        assert_eq!(entries(&place.copies), 0);
    }

    #[test]
    fn a_command_that_cannot_start_is_reported_in_the_run_and_its_receipt() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let run = run(&sandbox, request(&place, &["no-such-program"])).unwrap();
        assert!(matches!(run.outcome.exit, GuestExit::NotStarted(_)));
        assert!(run.receipt.changeset.is_empty());
    }

    #[test]
    fn each_failure_returns_its_code_and_leaves_nothing_behind() {
        let cases: Vec<(FakeMachine, FakeEgress, ErrorCode)> = vec![
            (
                FakeMachine {
                    cannot_boot: true,
                    ..Default::default()
                },
                FakeEgress::default(),
                ErrorCode::SandboxUnavailable,
            ),
            (
                FakeMachine {
                    interface: Some("eth0".into()),
                    ..Default::default()
                },
                FakeEgress::default(),
                ErrorCode::StartCheckFailed,
            ),
            (
                FakeMachine {
                    loses_guest: true,
                    ..Default::default()
                },
                FakeEgress::default(),
                ErrorCode::GuestLost,
            ),
            (
                FakeMachine::default(),
                FakeEgress {
                    cannot_listen: true,
                },
                ErrorCode::EgressFailed,
            ),
        ];
        for (machine, egress, code) in cases {
            let place = place();
            let cloner = DiskCloner::new(&place.copies);
            let sandbox = Sandbox::new(
                &cloner,
                &machine,
                &egress,
                &TreeImages,
                ampoule_testkit::FAKE_BUILD,
            );
            let error: Error = match run(&sandbox, request(&place, &["write", "/work/x", "y"])) {
                Err(error) => error,
                Ok(_) => panic!("a run that should fail for {code:?} succeeded"),
            };
            assert_eq!(error.code(), code);
            assert_eq!(
                fs::read_to_string(place.project.join("notes.txt")).unwrap(),
                "before"
            );
            assert_eq!(
                entries(&place.copies),
                0,
                "a copy was left behind for {code:?}"
            );
        }
    }

    #[test]
    fn a_run_cannot_give_a_guest_the_workspace_folder_twice() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let mut bad = request(&place, &["exit", "0"]);
        bad.request.grants = vec![ampoule_sandbox::Grant {
            host: place.project.clone(),
            guest: "/work".into(),
            access: Access::ReadOnly,
        }];
        assert!(run(&sandbox, bad).is_err());
        assert_eq!(entries(&place.copies), 0);
    }

    #[test]
    fn a_receipt_names_a_secret_and_its_hosts_but_never_holds_its_value() {
        use ampoule_sandbox::{Secret, SecretBinding};
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let mut bound = request(&place, &["exit", "0"]);
        bound.request.rules = EgressRules::new(
            vec![ampoule_sandbox::HostRule::Name(
                Host::new("allowed.example").unwrap(),
            )],
            vec![SecretBinding {
                name: "TOKEN".into(),
                hosts: vec![Host::new("allowed.example").unwrap()],
            }],
            vec![Secret::new("TOKEN", "value-that-must-not-appear").unwrap()],
        )
        .unwrap();
        let run = run(&sandbox, bound).unwrap();
        assert_eq!(run.receipt.bindings[0].name, "TOKEN");
        assert!(!format!("{:?}", run.receipt).contains("value-that-must-not-appear"));
    }

    #[test]
    fn a_command_past_its_time_limit_is_stopped_and_its_receipt_says_so() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let mut limited = request(&place, &["hang"]);
        limited.command.timeout = Some(std::time::Duration::from_millis(200));
        let started = std::time::Instant::now();
        let run = run(&sandbox, limited).unwrap();
        assert_eq!(run.outcome.exit, GuestExit::TimedOut);
        assert_eq!(run.receipt.commands[0].exit, GuestExit::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        run.workspace.delete().unwrap();
        assert_eq!(entries(&place.copies), 0);
    }

    #[test]
    fn an_interrupted_command_is_stopped_and_its_receipt_says_so() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut interrupted = request(&place, &["hang"]);
        interrupted.command.interrupted = Some(flag);
        let run = run(&sandbox, interrupted).unwrap();
        assert_eq!(run.receipt.commands[0].exit, GuestExit::Interrupted);
    }

    /// A machine that records the root it was asked to boot, and boots the fake.
    #[derive(Default)]
    struct Recording {
        roots: std::sync::Mutex<Vec<PathBuf>>,
        inner: FakeMachine,
    }

    impl ampoule_sandbox::Machine for Recording {
        fn boot(
            &self,
            world: &ampoule_sandbox::World,
        ) -> Result<Box<dyn ampoule_sandbox::Guest>, Error> {
            self.roots.lock().unwrap().push(world.image.clone());
            self.inner.boot(world)
        }
    }

    #[test]
    fn a_guest_boots_a_clone_of_the_image_which_is_removed_with_the_run() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            Recording::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let run = run(&sandbox, request(&place, &["exit", "0"])).unwrap();
        let roots = machine.roots.lock().unwrap().clone();
        assert_eq!(roots.len(), 1);
        assert_ne!(roots[0], place.image, "the guest booted the image itself");
        assert!(
            roots[0].starts_with(&place.copies),
            "{}",
            roots[0].display()
        );
        assert!(!roots[0].exists(), "the image's clone outlived the run");
        run.workspace.delete().unwrap();
        assert_eq!(entries(&place.copies), 0);
    }

    #[test]
    fn an_image_that_is_not_the_one_named_is_refused_and_nothing_boots() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            Recording::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let named = tree_digest(&place.image).unwrap();
        fs::write(place.image.join("etc/os-release"), "a changed image").unwrap();
        let error = match run(&sandbox, request_with_digest(&place, &named)) {
            Err(error) => error,
            Ok(_) => panic!("a changed image was booted"),
        };
        assert_eq!(error.code(), ErrorCode::ImageMismatch);
        match error {
            Error::ImageMismatch { expected, found } => {
                assert_eq!(expected, named);
                assert_eq!(found, tree_digest(&place.image).unwrap());
            }
            other => panic!("{other:?}"),
        }
        assert!(
            machine.roots.lock().unwrap().is_empty(),
            "a guest was booted"
        );
        assert_eq!(entries(&place.copies), 0, "a copy was left behind");
    }

    #[test]
    fn an_image_that_cannot_be_read_boots_nothing_and_leaves_nothing() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            Recording::default(),
            FakeEgress::default(),
        );
        let unreadable = ampoule_testkit::FakeImages::default();
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &unreadable,
            ampoule_testkit::FAKE_BUILD,
        );
        let error = run(&sandbox, request(&place, &["exit", "0"]))
            .err()
            .unwrap();
        assert_eq!(error.code(), ErrorCode::SandboxUnavailable);
        let mut missing = request(&place, &["exit", "0"]);
        missing.request.image = place.image.join("no-such-folder");
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let error = run(&sandbox, missing).err().unwrap();
        assert_eq!(error.code(), ErrorCode::SandboxUnavailable);
        assert!(machine.roots.lock().unwrap().is_empty());
        assert_eq!(entries(&place.copies), 0);
    }

    /// Images that answer the right digest once, then another, as an image changed while it was
    /// cloned would.
    struct ChangesWhileCloned {
        calls: std::sync::atomic::AtomicUsize,
        first: String,
    }

    impl ampoule_sandbox::Images for ChangesWhileCloned {
        fn digest(&self, _image: &Path) -> Result<String, Error> {
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(if call == 0 {
                self.first.clone()
            } else {
                "e".repeat(64)
            })
        }
    }

    #[test]
    fn an_image_that_changes_while_it_is_cloned_is_refused_and_nothing_boots() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            Recording::default(),
            FakeEgress::default(),
        );
        let images = ChangesWhileCloned {
            calls: Default::default(),
            first: tree_digest(&place.image).unwrap(),
        };
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &images,
            ampoule_testkit::FAKE_BUILD,
        );
        let error = run(&sandbox, request(&place, &["exit", "0"]))
            .err()
            .unwrap();
        assert_eq!(error.code(), ErrorCode::ImageMismatch);
        assert_eq!(
            images.calls.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "checked before and after the clone"
        );
        assert!(
            machine.roots.lock().unwrap().is_empty(),
            "a guest was booted"
        );
        assert_eq!(entries(&place.copies), 0, "a copy was left behind");
    }

    #[test]
    fn the_stamped_adapter_gives_a_run_the_same_answer_as_the_hashing_one() {
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &ampoule_image::StampedImages,
            ampoule_testkit::FAKE_BUILD,
        );
        for _ in 0..2 {
            let run = run(&sandbox, request(&place, &["exit", "0"])).unwrap();
            run.workspace.delete().unwrap();
        }
        fs::write(place.image.join("etc/os-release"), "changed").unwrap();
        // The stamp was for the image before the change: the adapter sees the change, hashes again,
        // and a request that names the new digest runs.
        let run = run(&sandbox, request(&place, &["exit", "0"]));
        assert!(run.is_ok(), "a stale stamp answered for a changed image");
    }

    /// A sandbox over the real copy and relay, and the fake machine.
    fn with_sandbox<T>(place: &Place, machine: FakeMachine, body: impl FnOnce(&Sandbox) -> T) -> T {
        let (cloner, egress) = (DiskCloner::new(&place.copies), FakeEgress::default());
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        body(&sandbox)
    }

    /// A product runs several commands in one sandbox session (ADR 0021): each sees what the one
    /// before it wrote, and one receipt and one changeset hold them all.
    #[test]
    fn a_sandbox_session_runs_commands_over_one_copy_with_one_receipt() {
        let place = place();
        let mut run = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let wrote = session
                .exec(GuestCommand::new(["write", "/work/made.txt", "first"]))
                .unwrap();
            assert_eq!(wrote.exit, GuestExit::Code(0));
            let read = session
                .exec(GuestCommand::new(["cat", "/work/made.txt"]))
                .unwrap();
            assert_eq!(
                read.stdout, b"first",
                "the second command saw the first's file"
            );
            session
                .exec(GuestCommand::new(["write", "/work/notes.txt", "after"]))
                .unwrap();
            session.finish().unwrap()
        });
        assert_eq!(
            run.receipt.changeset.added,
            [ampoule_sandbox::Change::file("made.txt")]
        );
        assert_eq!(
            run.receipt.changeset.changed,
            [ampoule_sandbox::Change::file("notes.txt")]
        );
        let commands: Vec<(String, GuestExit)> = run
            .receipt
            .commands
            .iter()
            .map(|c| (c.argv[0].clone(), c.exit))
            .collect();
        assert_eq!(
            commands,
            [
                ("write".to_string(), GuestExit::Code(0)),
                ("cat".to_string(), GuestExit::Code(0)),
                ("write".to_string(), GuestExit::Code(0)),
            ]
        );
        run.apply().unwrap();
        assert_eq!(
            fs::read_to_string(place.project.join("notes.txt")).unwrap(),
            "after"
        );
    }

    /// A command's time limit is its outcome: the sandbox session goes on, and its receipt says how
    /// each command ended.
    #[test]
    fn a_command_at_its_limit_does_not_end_the_sandbox_session() {
        let place = place();
        let run = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let mut hang = GuestCommand::new(["hang"]);
            hang.timeout = Some(std::time::Duration::from_millis(100));
            assert_eq!(session.exec(hang).unwrap().exit, GuestExit::TimedOut);
            assert_eq!(
                session.exec(GuestCommand::new(["exit", "0"])).unwrap().exit,
                GuestExit::Code(0)
            );
            session.finish().unwrap()
        });
        let exits: Vec<GuestExit> = run.receipt.commands.iter().map(|c| c.exit).collect();
        assert_eq!(exits, [GuestExit::TimedOut, GuestExit::Code(0)]);
    }

    /// A failure ends the sandbox session: the copies are gone, and every later call says so.
    #[test]
    fn a_lost_guest_ends_the_sandbox_session_and_leaves_nothing() {
        let place = place();
        let lost = FakeMachine {
            loses_guest: true,
            ..Default::default()
        };
        with_sandbox(&place, lost, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let first = session.exec(GuestCommand::new(["exit", "0"])).unwrap_err();
            assert_eq!(first.code(), ErrorCode::GuestLost);
            assert_eq!(entries(&place.copies), 0, "a copy outlived the failure");
            let again = session.exec(GuestCommand::new(["exit", "0"])).unwrap_err();
            assert_eq!(again.code(), ErrorCode::GuestLost);
            let finished = session.finish().err().map(|e| e.code());
            assert_eq!(finished, Some(ErrorCode::GuestLost));
        });
    }

    /// A sandbox session nobody finishes is deleted when it is dropped.
    #[test]
    fn dropping_a_sandbox_session_deletes_it() {
        let place = place();
        with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            session
                .exec(GuestCommand::new(["write", "/work/notes.txt", "changed"]))
                .unwrap();
            assert!(entries(&place.copies) > 0);
            drop(session);
        });
        assert_eq!(entries(&place.copies), 0);
        assert_eq!(
            fs::read_to_string(place.project.join("notes.txt")).unwrap(),
            "before"
        );
    }

    /// What the project ignores stays out of the review and is not applied (ADR 0022): a build's
    /// output is in the copy for the next command, not in the changeset.
    #[test]
    fn ignored_paths_stay_out_of_the_review_and_are_not_applied() {
        let place = place();
        fs::write(place.project.join(".gitignore"), "target/\n").unwrap();
        fs::create_dir_all(place.project.join("target")).unwrap();
        let mut run = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            for command in [
                ["write", "/work/target/app", "built"],
                ["write", "/work/src.rs", "code"],
            ] {
                session.exec(GuestCommand::new(command)).unwrap();
            }
            let seen = session
                .exec(GuestCommand::new(["cat", "/work/target/app"]))
                .unwrap();
            assert_eq!(seen.stdout, b"built", "the next command sees the build");
            session.finish().unwrap()
        });
        assert_eq!(
            run.receipt.changeset.added,
            [ampoule_sandbox::Change::file("src.rs")]
        );
        assert_eq!(
            run.ignored.added,
            [ampoule_sandbox::Change::file("target/app")]
        );
        assert_eq!(run.receipt.ignored.added, 1);
        run.apply().unwrap();
        assert!(place.project.join("src.rs").exists());
        assert!(
            !place.project.join("target/app").exists(),
            "an ignored file was applied"
        );
    }

    /// The rules are the project's as the copy was made: a command that rewrites `.gitignore`
    /// hides nothing, and its change to `.gitignore` is reviewed (ADR 0022).
    #[test]
    fn a_command_cannot_hide_its_changes_by_rewriting_gitignore() {
        let place = place();
        fs::write(place.project.join(".gitignore"), "target/\n").unwrap();
        let run = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            session
                .exec(GuestCommand::new(["write", "/work/.gitignore", "*\n"]))
                .unwrap();
            session
                .exec(GuestCommand::new(["write", "/work/secret.rs", "hidden?"]))
                .unwrap();
            session.finish().unwrap()
        });
        assert_eq!(
            run.receipt.changeset.added,
            [ampoule_sandbox::Change::file("secret.rs")]
        );
        assert_eq!(
            run.receipt.changeset.changed,
            [ampoule_sandbox::Change::file(".gitignore")]
        );
        assert!(run.ignored.is_empty());
    }

    /// A `review` pattern brings an ignored path back into the review, and into what is applied.
    #[test]
    fn a_review_pattern_brings_an_ignored_path_back() {
        let place = place();
        fs::write(place.project.join(".gitignore"), "dist/\n").unwrap();
        fs::create_dir_all(place.project.join("dist")).unwrap();
        let mut request = world(&place);
        request.review = vec!["dist/".to_string()];
        let mut run = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(request).unwrap();
            session
                .exec(GuestCommand::new(["write", "/work/dist/app.js", "bundle"]))
                .unwrap();
            session.finish().unwrap()
        });
        assert_eq!(
            run.receipt.changeset.added,
            [ampoule_sandbox::Change::file("dist/app.js")]
        );
        run.apply().unwrap();
        assert!(place.project.join("dist/app.js").exists());
    }

    /// Every command gets the non-interactive defaults, and its own variables win (ADR 0024).
    #[test]
    fn every_command_gets_the_non_interactive_defaults_under_its_own() {
        let place = place();
        let outcome = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut command = GuestCommand::new(["env"]);
            command.env = vec![("PAGER".into(), "less".into())];
            sandbox.run(world(&place), command).unwrap().0
        });
        let text = String::from_utf8(outcome.stdout).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (name, value) in ampoule_sandbox::NON_INTERACTIVE {
            assert!(
                lines.contains(&format!("{name}={value}").as_str()),
                "{text}"
            );
        }
        // The command's own comes after the default, so the guest takes it.
        let pagers: Vec<&&str> = lines.iter().filter(|l| l.starts_with("PAGER=")).collect();
        assert_eq!(pagers.last().map(|l| **l), Some("PAGER=less"), "{text}");
    }

    /// A product reads a command's output as it comes, through a sink (ADR 0021).
    #[test]
    fn a_product_reads_a_commands_output_as_it_comes() {
        use std::sync::{Arc, Mutex};
        let place = place();
        let seen: Arc<Mutex<Vec<u8>>> = Arc::default();
        let into = seen.clone();
        let (outcome, _run) = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut command = GuestCommand::new(["exit", "0", "hello"]);
            command.output = Some(ampoule_sandbox::OutputSink::new(move |stream, data| {
                if stream == ampoule_sandbox::Stream::Stdout {
                    into.lock().unwrap().extend_from_slice(data);
                }
            }));
            sandbox.run(world(&place), command).unwrap()
        });
        assert_eq!(outcome.stdout, b"hello");
        assert_eq!(*seen.lock().unwrap(), b"hello");
    }

    fn request_with_digest(place: &Place, digest: &str) -> Ask {
        let mut ask = request(place, &["exit", "0"]);
        ask.request.image_digest = digest.to_string();
        ask
    }
}

/// What a product does to run a program in the native sandbox (ADR kvq7, ADR 0018): a request, one
/// start, a service it stops, and the GPU grant it reports. The fake confiner checks the request as
/// the core does; the real ones are in `ampoule-appsandbox` and `ampoule-landlock`.
mod native {
    use ampoule_sandbox::{Confiner, ErrorCode, GpuGrant, SocketGrant, MAX_SOCKET_PATH_BYTES};
    use ampoule_testkit::native::sleeping_program;
    use ampoule_testkit::FakeConfiner;
    use sequester::{Service, ServiceState};

    #[test]
    fn a_program_is_started_confined_and_stopped_as_a_service() {
        let dir = tempfile::tempdir().unwrap();
        let confiner: Box<dyn Confiner> = Box::new(FakeConfiner::default());
        let mut service: Box<dyn Service> = confiner
            .start(&sleeping_program(dir.path()))
            .unwrap()
            .service;
        assert_eq!(service.state().unwrap(), ServiceState::Running);
        let stopped = service.stop().unwrap();
        assert!(stopped.peak_memory > 0);
    }

    /// A product asks for the GPU, and learns whether the sandbox could withhold it had it not.
    #[test]
    fn the_gpu_grant_says_whether_it_is_a_guarantee() {
        let dir = tempfile::tempdir().unwrap();
        let mut request = sleeping_program(dir.path());
        assert!(!request.gpu, "the GPU is off by default");
        request.gpu = true;
        let cannot = FakeConfiner::default();
        assert_eq!(
            GpuGrant::of(&request, &cannot),
            GpuGrant {
                granted: true,
                enforced: false
            }
        );
        let can = FakeConfiner {
            withholds_gpu: true,
            ..FakeConfiner::default()
        };
        assert!(GpuGrant::of(&request, &can).enforced);
    }

    /// A product names a socket, passes `{socket}` to its program, and gets the path to connect to,
    /// with the grant that says whether a program without one is kept from making one (ADR 0040).
    /// The connection itself is in the adapters' contract, which runs real programs.
    #[test]
    fn a_socket_is_named_and_its_path_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut request = sleeping_program(dir.path());
        request.socket = Some("server.sock".into());
        request.args.extend(["--host".into(), "{socket}".into()]);
        let confiner = FakeConfiner::default();
        let grant = SocketGrant::of(&request, &confiner);
        assert!(grant.granted && !grant.enforced);
        let run = confiner.start(&request).unwrap();
        let path = run.socket.expect("the socket's path");
        assert!(path.ends_with("server.sock"));
        assert!(path.as_os_str().len() <= MAX_SOCKET_PATH_BYTES);
    }

    #[test]
    fn a_file_named_twice_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut request = sleeping_program(dir.path());
        request.files.push(request.files[0].clone());
        match FakeConfiner::default().start(&request) {
            Err(error) => assert_eq!(error.code(), ErrorCode::PolicyInvalid),
            Ok(_) => panic!("started"),
        }
    }
}

/// What a product gets when it asks for a read-only grant of a folder (ADR 0038): a folder of many
/// small files reaches the guest as a disk, written when the run starts and removed when it ends, and
/// any other grant stays a share. The writer is the fake; the real one is `ampoule-erofs`.
#[cfg(unix)]
mod grant_disks {
    use std::fs;
    use std::path::{Path, PathBuf};

    use ampoule_clone::DiskCloner;
    use ampoule_image::{tree_digest, TreeImages};
    use ampoule_sandbox::{
        Access, EgressRules, Grant, GrantTransport, GuestCommand, Request, Sandbox,
    };
    use ampoule_testkit::{FakeDiskWriter, FakeEgress, FakeMachine};

    struct Place {
        _dir: tempfile::TempDir,
        project: PathBuf,
        image: PathBuf,
        copies: PathBuf,
        scratch: PathBuf,
    }

    fn place() -> Place {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (project, image, copies, scratch) = (
            root.join("project"),
            root.join("image"),
            root.join("copies"),
            root.join("scratch"),
        );
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(image.join("etc")).unwrap();
        fs::write(image.join("etc/os-release"), "a test image").unwrap();
        fs::create_dir_all(&scratch).unwrap();
        Place {
            _dir: dir,
            project,
            image,
            copies,
            scratch,
        }
    }

    /// A folder with `count` files of `size` bytes each.
    fn folder_of(place: &Place, name: &str, count: usize, size: usize) -> PathBuf {
        let folder = place._dir.path().join(name);
        fs::create_dir_all(&folder).unwrap();
        for n in 0..count {
            fs::write(folder.join(format!("f{n:05}")), vec![b'x'; size]).unwrap();
        }
        folder
    }

    fn grant(host: &Path, guest: &str, access: Access) -> Grant {
        Grant {
            host: host.to_path_buf(),
            guest: guest.to_string(),
            access,
        }
    }

    fn request(place: &Place, grants: Vec<Grant>) -> Request {
        Request {
            source: place.project.clone(),
            image: place.image.clone(),
            image_digest: tree_digest(&place.image).unwrap(),
            grants,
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

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
    }

    #[test]
    fn a_read_only_grant_of_many_small_files_is_a_disk_and_the_others_are_shares() {
        let place = place();
        let many = folder_of(&place, "many", 1200, 20);
        let few = folder_of(&place, "few", 3, 20);
        let writable = folder_of(&place, "writable", 1200, 20);
        let (cloner, machine, egress, writer) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
            FakeDiskWriter::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        )
        .with_disks(&writer, &place.scratch);
        let request = request(
            &place,
            vec![
                grant(&many, "/vendor", Access::ReadOnly),
                grant(&few, "/few", Access::ReadOnly),
                grant(&writable, "/writable", Access::ReadWrite),
            ],
        );
        let (_, run) = sandbox
            .run(request, GuestCommand::new(["exit", "0"]))
            .unwrap();
        let by_guest = |guest: &str| {
            run.receipt
                .grants
                .iter()
                .find(|g| g.guest == guest)
                .unwrap_or_else(|| panic!("no grant {guest}"))
                .clone()
        };
        let vendor = by_guest("/vendor");
        assert_eq!(vendor.transport, GrantTransport::Disk);
        assert_eq!(vendor.image_digest.as_ref().map(String::len), Some(64));
        assert_eq!(vendor.skipped, 0);
        for share in ["/work", "/few", "/writable"] {
            let record = by_guest(share);
            assert_eq!(record.transport, GrantTransport::Share, "{share}");
            assert_eq!(record.image_digest, None, "{share}");
        }
        // The guest reports the disk as a read-only mount at the grant's path, which the start checks
        // required, and the receipt keeps the order of the request.
        assert!(run
            .receipt
            .checks
            .mounts
            .iter()
            .any(|(path, read_only)| path == "/vendor" && *read_only));
        let order: Vec<&str> = run
            .receipt
            .grants
            .iter()
            .map(|g| g.guest.as_str())
            .collect();
        assert_eq!(order, ["/work", "/vendor", "/few", "/writable"]);
        assert_eq!(
            entries(&place.scratch),
            0,
            "the image is removed when the run ends"
        );
    }

    #[test]
    fn a_sandbox_without_a_disk_writer_gives_every_grant_as_a_share() {
        let place = place();
        let many = folder_of(&place, "many", 1200, 20);
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let (_, run) = sandbox
            .run(
                request(&place, vec![grant(&many, "/vendor", Access::ReadOnly)]),
                GuestCommand::new(["exit", "0"]),
            )
            .unwrap();
        assert!(run
            .receipt
            .grants
            .iter()
            .all(|g| g.transport == GrantTransport::Share));
    }

    #[test]
    fn the_image_is_removed_when_the_guest_cannot_boot_when_the_session_is_dropped_and_when_it_ends(
    ) {
        let place = place();
        let many = folder_of(&place, "many", 1200, 20);
        let (cloner, egress, writer) = (
            DiskCloner::new(&place.copies),
            FakeEgress::default(),
            FakeDiskWriter::default(),
        );
        let ask = || request(&place, vec![grant(&many, "/vendor", Access::ReadOnly)]);

        // The guest cannot boot: nothing is left, neither an image nor a copy.
        let broken = FakeMachine {
            cannot_boot: true,
            ..FakeMachine::default()
        };
        let sandbox = Sandbox::new(
            &cloner,
            &broken,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        )
        .with_disks(&writer, &place.scratch);
        assert!(sandbox.open(ask()).is_err());
        assert_eq!(entries(&place.scratch), 0);
        assert_eq!(entries(&place.copies), 0);

        // A session that is open holds the image; dropping it removes it.
        let machine = FakeMachine::default();
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        )
        .with_disks(&writer, &place.scratch);
        let session = sandbox.open(ask()).unwrap();
        assert_eq!(
            entries(&place.scratch),
            1,
            "the guest has its image while it runs"
        );
        drop(session);
        assert_eq!(entries(&place.scratch), 0);

        // A session that is finished removes it too, before the receipt is read.
        let mut session = sandbox.open(ask()).unwrap();
        session.exec(GuestCommand::new(["exit", "0"])).unwrap();
        let _run = session.finish().unwrap();
        assert_eq!(entries(&place.scratch), 0);
    }

    #[test]
    fn an_image_that_cannot_be_written_stops_the_request_before_anything_is_copied() {
        let place = place();
        let many = folder_of(&place, "many", 1200, 20);
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let full = FakeDiskWriter { disk_full: true };
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        )
        .with_disks(&full, &place.scratch);
        let error = sandbox
            .open(request(
                &place,
                vec![grant(&many, "/vendor", Access::ReadOnly)],
            ))
            .err()
            .expect("an error");
        assert_eq!(error.code(), ampoule_sandbox::ErrorCode::GrantImageFailed);
        assert_eq!(entries(&place.copies), 0, "nothing was copied");
        assert_eq!(entries(&place.scratch), 0);
    }

    #[test]
    fn an_interrupt_while_an_image_is_written_stops_the_request_before_anything_is_copied() {
        let place = place();
        let many = folder_of(&place, "many", 1200, 20);
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let writer = FakeDiskWriter::default();
        let interrupted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        )
        .with_interrupt(interrupted)
        .with_disks(&writer, &place.scratch);
        let error = sandbox
            .open(request(
                &place,
                vec![grant(&many, "/vendor", Access::ReadOnly)],
            ))
            .err()
            .expect("an error");
        assert_eq!(error.code(), ampoule_sandbox::ErrorCode::Interrupted);
        assert_eq!(entries(&place.copies), 0, "nothing was copied");
        assert_eq!(entries(&place.scratch), 0, "no image was left");
    }

    #[test]
    #[cfg(unix)]
    fn a_name_that_is_not_utf8_refuses_the_run_and_names_the_grant() {
        use ampoule_sandbox::Error;
        use std::os::unix::ffi::OsStrExt;
        let place = place();
        let many = folder_of(&place, "many", 1200, 20);
        // Some file systems (APFS) refuse such a name: there is then nothing to refuse.
        let bad = many.join(std::ffi::OsStr::from_bytes(b"bad-\xff-name"));
        if fs::write(&bad, "x").is_err() {
            return;
        }
        let (cloner, machine, egress, writer) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
            FakeDiskWriter::default(),
        );
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &TreeImages,
            ampoule_testkit::FAKE_BUILD,
        )
        .with_disks(&writer, &place.scratch);
        let error = sandbox
            .open(request(
                &place,
                vec![grant(&many, "/vendor", Access::ReadOnly)],
            ))
            .err()
            .expect("an error");
        match error {
            Error::GrantEntryUnsupported { grant, entry } => {
                assert_eq!(grant, "/vendor");
                assert!(entry.as_os_str().as_bytes().ends_with(b"bad-\xff-name"));
            }
            other => panic!("expected GrantEntryUnsupported, got {other:?}"),
        }
        assert_eq!(entries(&place.scratch), 0);
    }
}

/// What a product does to give a guest a toolchain (ADR 0027): find the pack in a catalog, have the
/// store fetch it through a download, and mount it. The download is the fake, serving an archive
/// built here; the real one is `ampoule-download`.
#[cfg(unix)]
mod toolchains {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::Ordering;

    use ampoule_testkit::{FakeDiskWriter, FakeDownload};
    use ampoule_toolchain::{Catalog, Store, ToolchainRef};

    /// A gzip tar with one top folder holding `bin/tool`, and its SHA-256.
    fn archive() -> (Vec<u8>, String) {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let body = b"#!/bin/sh\necho tool\n";
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(body.len() as u64);
        header.set_entry_type(tar::EntryType::Regular);
        builder
            .append_data(&mut header, "tool-1.0/bin/tool", &body[..])
            .unwrap();
        let bytes = builder.into_inner().unwrap().finish().unwrap();
        let sha = {
            use sha2::Digest;
            sha2::Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        (bytes, sha)
    }

    /// A catalog of the one pack, with the tree digest the archive gives.
    fn catalog(sha: &str, tree: &str) -> Catalog {
        Catalog::parse(&format!(
            "part tool 1.0 {arch} top https://example.test/tool.tar.gz {sha}\ntree tool 1.0 {arch} {tree}\n",
            arch = std::env::consts::ARCH
        ))
        .unwrap()
    }

    /// The tree digest of the archive, as the catalog's maintainer learns it.
    fn tree_of(download: &FakeDownload, sha: &str) -> String {
        let zero = "0".repeat(64);
        let pack = catalog(sha, &zero)
            .find(
                &ToolchainRef::parse("tool@1.0").unwrap(),
                std::env::consts::ARCH,
            )
            .unwrap()
            .clone();
        let dir = tempfile::tempdir().unwrap();
        Store::assemble(&pack, download, &dir.path().join("pack"), &|_| {}).unwrap()
    }

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
    }

    #[test]
    fn an_interrupt_while_a_pack_image_is_written_keeps_nothing() {
        let (bytes, sha) = archive();
        let download = FakeDownload::default();
        download.serve("/tool.tar.gz", bytes);
        let tree = tree_of(&download, &sha);
        let catalog = catalog(&sha, &tree);
        let pack = catalog
            .find(
                &ToolchainRef::parse("tool@1.0").unwrap(),
                std::env::consts::ARCH,
            )
            .unwrap();
        let home = tempfile::tempdir().unwrap();
        let interrupted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let store = Store::new(home.path().join("toolchains")).with_interrupt(interrupted);
        let error = store
            .ensure(pack, &download, &FakeDiskWriter::default(), &|_| {})
            .expect_err("an error");
        assert_eq!(error.code(), "toolchain_interrupted");
        assert!(!store.image(pack).exists(), "no image was kept");
    }

    #[test]
    fn a_pack_is_fetched_once_checked_and_given_to_a_run() {
        use ampoule_sandbox::{EgressRules, GuestCommand, PackMount, Request, Sandbox};
        let (bytes, sha) = archive();
        let download = FakeDownload::default();
        download.serve("/tool.tar.gz", bytes);
        let tree = tree_of(&download, &sha);
        let catalog = catalog(&sha, &tree);
        let pack = catalog
            .find(
                &ToolchainRef::parse("tool@1.0").unwrap(),
                std::env::consts::ARCH,
            )
            .unwrap();
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(home.path().join("toolchains"));
        let before = download.fetches.load(Ordering::SeqCst);
        let packed = store
            .ensure(pack, &download, &FakeDiskWriter::default(), &|_| {})
            .unwrap();
        assert!(packed.path.is_file());
        assert_eq!(packed.digest.len(), 64);
        store
            .ensure(pack, &download, &FakeDiskWriter::default(), &|_| {})
            .unwrap();
        assert_eq!(
            download.fetches.load(Ordering::SeqCst) - before,
            1,
            "fetched once"
        );

        // A run mounts it read-only, with its bin first on PATH, and its receipt names it.
        let project = home.path().join("project");
        let image = home.path().join("image");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(image.join("etc")).unwrap();
        let cloner = ampoule_clone::DiskCloner::new(home.path().join("copies"));
        let machine = ampoule_testkit::FakeMachine::default();
        let egress = ampoule_testkit::FakeEgress::default();
        let sandbox = Sandbox::new(
            &cloner,
            &machine,
            &egress,
            &ampoule_image::TreeImages,
            ampoule_testkit::FAKE_BUILD,
        );
        let request = Request {
            source: project,
            image: image.clone(),
            image_digest: ampoule_image::tree_digest(&image).unwrap(),
            grants: vec![],
            rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
            memory_mib: 256,
            cpus: 1,
            review: vec![],
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
            toolchains: vec![PackMount {
                tool: "tool".into(),
                version: "1.0".into(),
                digest: tree.clone(),
                image: packed.path.clone(),
                image_digest: packed.digest.clone(),
                resolved: false,
            }],
        };
        let (outcome, run) = sandbox.run(request, GuestCommand::new(["env"])).unwrap();
        let env = String::from_utf8(outcome.stdout).unwrap();
        assert!(
            env.lines()
                .any(|l| l.starts_with("PATH=/toolchains/tool/bin:")),
            "{env}"
        );
        // The pack is a disk: the guest reports it as a read-only mount, and the receipt names both
        // digests, the tree's and the image's (ADR 0037).
        assert!(run
            .receipt
            .checks
            .mounts
            .iter()
            .any(|(path, read_only)| path == "/toolchains/tool" && *read_only));
        assert_eq!(run.receipt.toolchains[0].digest, tree);
        assert_eq!(run.receipt.toolchains[0].image_digest, packed.digest);
        assert!(!run.receipt.toolchains[0].resolved);
    }

    /// What a download serves for `node@1.0.0` on aarch64: the vendor's checksum list, and the archive.
    fn node_vendor(download: &FakeDownload) -> String {
        let (bytes, sha) = archive();
        download.serve(
            "/dist/v1.0.0/SHASUMS256.txt",
            format!("{sha}  node-v1.0.0-linux-arm64.tar.gz\n").into_bytes(),
        );
        download.serve("/dist/v1.0.0/node-v1.0.0-linux-arm64.tar.gz", bytes);
        sha
    }

    /// A product resolves a pack on its user's machine (ADR 0036), pins it in a lock beside the
    /// policy, and finds it again through a catalog made of the shipped one and the lock.
    #[test]
    fn a_pack_is_resolved_pinned_in_a_lock_and_found_through_the_catalog() {
        use ampoule_toolchain::{add_to_lock, lock_path, read_lock, resolve};
        let download = FakeDownload::default();
        let sha = node_vendor(&download);
        let reference = ToolchainRef::parse("node@1.0.0").unwrap();
        let pack = resolve(&download, &reference, "aarch64", &|_| {}).unwrap();
        assert!(pack.resolved);
        assert_eq!(pack.parts.len(), 1);
        assert_eq!(pack.parts[0].sha256, sha);
        assert_eq!(
            pack.parts[0].url,
            "https://nodejs.org/dist/v1.0.0/node-v1.0.0-linux-arm64.tar.gz"
        );
        assert_eq!(pack.tree.len(), 64);

        // The lock is beside the policy file, named from it, and made on first use.
        let dir = tempfile::tempdir().unwrap();
        let policy = dir.path().join("ampoule.toml");
        let lock = lock_path(&policy);
        assert_eq!(lock, dir.path().join("ampoule.lock"));
        assert!(
            read_lock(&lock).unwrap().packs().is_empty(),
            "no lock, no packs"
        );
        add_to_lock(&lock, &pack).unwrap();
        let first = fs::read_to_string(&lock).unwrap();
        add_to_lock(&lock, &pack).unwrap();
        assert_eq!(
            fs::read_to_string(&lock).unwrap(),
            first,
            "the same pack, the same file"
        );

        // A run's catalog: the shipped rows, and the lock's, which are resolved here.
        let catalog = Catalog::builtin()
            .unwrap()
            .with_lock(&read_lock(&lock).unwrap())
            .unwrap();
        let found = catalog.find(&reference, "aarch64").unwrap();
        assert!(found.resolved);
        assert_eq!(found.tree, pack.tree);
        let shipped = ToolchainRef::parse("node@26.14.0").unwrap();
        assert!(!catalog.find(&shipped, "aarch64").unwrap().resolved);
    }

    #[test]
    fn a_lock_keeps_its_other_packs_and_orders_them() {
        use ampoule_toolchain::{add_to_lock, read_lock, resolve};
        let download = FakeDownload::default();
        node_vendor(&download);
        let pack = resolve(
            &download,
            &ToolchainRef::parse("node@1.0.0").unwrap(),
            "aarch64",
            &|_| {},
        )
        .unwrap();
        let other = ampoule_toolchain::Pack {
            tool: "go".into(),
            version: "1.0".into(),
            ..pack.clone()
        };
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("p.lock");
        add_to_lock(&lock, &pack).unwrap();
        add_to_lock(&lock, &other).unwrap();
        let tools: Vec<String> = read_lock(&lock)
            .unwrap()
            .packs()
            .iter()
            .map(|p| p.tool.clone())
            .collect();
        assert_eq!(tools, ["go", "node"], "ordered, and both kept");
    }

    #[test]
    fn a_lock_row_that_differs_from_a_reviewed_one_is_a_conflict_and_the_same_row_is_reviewed() {
        let (_, sha) = archive();
        let one = catalog(&sha, &"1".repeat(64));
        let same = catalog(&sha, &"1".repeat(64));
        let other = catalog(&sha, &"2".repeat(64));
        let reference = ToolchainRef::parse("tool@1.0").unwrap();
        let arch = std::env::consts::ARCH;
        let merged = one.with_lock(&same).unwrap();
        assert!(!merged.find(&reference, arch).unwrap().resolved);
        let error = one.with_lock(&other).unwrap_err();
        assert_eq!(error.code(), "toolchain_lock_conflict");
    }

    #[test]
    fn a_tool_or_version_that_cannot_be_resolved_is_unknown_and_a_dead_host_is_a_fetch_failure() {
        use ampoule_toolchain::resolve;
        let download = FakeDownload::default();
        node_vendor(&download);
        let ask = |text: &str, download: &FakeDownload| {
            resolve(
                download,
                &ToolchainRef::parse(text).unwrap(),
                "aarch64",
                &|_| {},
            )
            .unwrap_err()
        };
        // A tool with no way to resolve it.
        assert_eq!(ask("nothing@1.0", &download).code(), "toolchain_unknown");
        // A version the vendor's list does not have.
        download.serve(
            "/dist/v9.9.9/SHASUMS256.txt",
            b"abc  something-else.tar.gz\n".to_vec(),
        );
        assert_eq!(ask("node@9.9.9", &download).code(), "toolchain_unknown");
        // A vendor that cannot be reached.
        let dead = FakeDownload {
            unreachable: true,
            ..FakeDownload::default()
        };
        assert_eq!(ask("node@1.0.0", &dead).code(), "toolchain_fetch_failed");
    }

    #[test]
    fn a_lock_row_that_cannot_be_read_is_refused_with_its_line() {
        use ampoule_toolchain::read_lock;
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("p.lock");
        fs::write(&lock, "# a comment\nnot a row\n").unwrap();
        let error = read_lock(&lock).unwrap_err();
        assert_eq!(error.code(), "toolchain_catalog_invalid");
        assert!(error.to_string().contains("line 2"), "{error}");
    }

    /// A product fetches a guest image as a pack is fetched (ADR 0028): a root archive, its absolute
    /// links kept, checked against its digest; a wrong archive keeps nothing.
    #[test]
    fn an_image_is_fetched_by_the_same_mechanism_and_checked() {
        use ampoule_toolchain::{fetch_into, Layout, Part};
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let mut file = tar::Header::new_gnu();
        file.set_mode(0o755);
        file.set_size(2);
        file.set_entry_type(tar::EntryType::Regular);
        builder
            .append_data(&mut file, "./usr/bin/busybox", &b"bb"[..])
            .unwrap();
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        builder
            .append_link(&mut link, "./usr/bin/sh", "/usr/bin/busybox")
            .unwrap();
        let bytes = builder.into_inner().unwrap().finish().unwrap();
        let sha = {
            use sha2::Digest;
            sha2::Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let download = FakeDownload::default();
        download.serve("/rootfs.tar.gz", bytes);
        let home = tempfile::tempdir().unwrap();
        let part = |sha: &str| Part {
            layout: Layout::Root,
            url: "https://example.test/rootfs.tar.gz".into(),
            sha256: sha.into(),
        };
        // The digest of the tree, as image/build pins it.
        let probe = home.path().join("probe/rootfs");
        let zero = "0".repeat(64);
        let error = fetch_into(
            &[part(&sha)],
            &[],
            &zero,
            &probe,
            &download,
            &|_| Ok(()),
            &|_| {},
        )
        .unwrap_err();
        let digest = match error {
            ampoule_toolchain::ToolchainError::Mismatch { found, .. } => found,
            other => panic!("{other:?}"),
        };
        assert!(!probe.exists(), "a tree of another digest is not kept");
        let image = home.path().join("images").join(&digest).join("rootfs");
        fetch_into(
            &[part(&sha)],
            &[],
            &digest,
            &image,
            &download,
            &|_| Ok(()),
            &|_| {},
        )
        .unwrap();
        assert_eq!(
            fs::read_link(image.join("usr/bin/sh")).unwrap(),
            Path::new("/usr/bin/busybox")
        );
        assert_eq!(ampoule_image::tree_digest(&image).unwrap(), digest);
        let other = home.path().join("other/rootfs");
        let error = fetch_into(
            &[part(&zero)],
            &[],
            &digest,
            &other,
            &download,
            &|_| Ok(()),
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(error.code(), "toolchain_mismatch");
        assert!(!other.exists());
    }

    #[test]
    fn a_download_or_a_pack_that_is_not_the_catalogs_is_refused_and_nothing_is_kept() {
        let (bytes, sha) = archive();
        let download = FakeDownload::default();
        download.serve("/tool.tar.gz", bytes);
        let tree = tree_of(&download, &sha);
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("toolchains");
        let store = Store::new(&root);
        let arch = std::env::consts::ARCH;
        let reference = ToolchainRef::parse("tool@1.0").unwrap();

        // The download is not the catalog's.
        let wrong = catalog(&"1".repeat(64), &tree);
        let error = store
            .ensure(
                wrong.find(&reference, arch).unwrap(),
                &download,
                &FakeDiskWriter::default(),
                &|_| {},
            )
            .unwrap_err();
        assert_eq!(error.code(), "toolchain_mismatch");
        assert_eq!(entries(&root), 0, "nothing is kept");

        // The tree is not the catalog's.
        let wrong = catalog(&sha, &"2".repeat(64));
        let error = store
            .ensure(
                wrong.find(&reference, arch).unwrap(),
                &download,
                &FakeDiskWriter::default(),
                &|_| {},
            )
            .unwrap_err();
        assert_eq!(error.code(), "toolchain_mismatch");
        assert_eq!(entries(&root), 0);

        // A pack changed on this machine after it was fetched is refused.
        let right = catalog(&sha, &tree);
        let pack = right.find(&reference, arch).unwrap();
        let image = store
            .ensure(pack, &download, &FakeDiskWriter::default(), &|_| {})
            .unwrap();
        fs::write(&image.path, "changed").unwrap();
        let error = store
            .ensure(pack, &download, &FakeDiskWriter::default(), &|_| {})
            .unwrap_err();
        assert_eq!(error.code(), "toolchain_mismatch");
        // The same in the background, as a run checks packs while its guest boots.
        let error = store
            .check_in_background(std::slice::from_ref(pack))
            .wait()
            .unwrap_err();
        assert_eq!(error.code(), "toolchain_mismatch");

        // A host that cannot be reached.
        let unreachable = FakeDownload {
            unreachable: true,
            ..FakeDownload::default()
        };
        let other = tempfile::tempdir().unwrap();
        let error = Store::new(other.path())
            .ensure(pack, &unreachable, &FakeDiskWriter::default(), &|_| {})
            .unwrap_err();
        assert_eq!(error.code(), "toolchain_fetch_failed");
    }
}

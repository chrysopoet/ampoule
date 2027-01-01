//! poet-sandbox used as another product would use it: through its library crates only, never its
//! command. A product runs a command in a copy and applies what it changed, opens a relay, runs a
//! command in the VM sandbox with a fake machine, and starts a program in the native sandbox.

#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use poet_proc::{Program, Start};
#[cfg(unix)]
use poet_proc_process::System;

#[cfg(unix)]
fn shell(script: &str) -> Start {
    Start::new("sh").args(["-c", script])
}

/// What a product does with a workspace: copy the caller's folder, run a command in the copy, read
/// what it changed, and apply it. Here the command runs on the host, in the copy.
#[cfg(unix)]
#[test]
fn a_command_runs_in_a_copy_and_what_it_changed_is_read_and_applied() {
    use poet_sandbox::Cloner;
    use poet_sandbox_clone::DiskCloner;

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
    assert_eq!(changes.added, [poet_sandbox::Change::file("added.txt")]);
    assert_eq!(changes.changed, [poet_sandbox::Change::file("notes.txt")]);
    assert_eq!(changes.deleted, [poet_sandbox::Change::file("old.txt")]);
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

    use poet_sandbox::{Egress, EgressRules, Host};
    use poet_sandbox_relay::RelayEgress;

    let scratch = tempfile::tempdir().unwrap();
    let rules = EgressRules::new(
        vec![poet_sandbox::HostRule::Name(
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

    use poet_sandbox::{
        Access, Changeset, EgressRules, Error, ErrorCode, GuestCommand, GuestExit, Host, Request,
        Sandbox,
    };
    use poet_sandbox_clone::DiskCloner;
    use poet_sandbox_testkit::{FakeEgress, FakeMachine};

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
        outcome: poet_sandbox::GuestOutcome,
        receipt: poet_sandbox::Receipt,
        workspace: poet_sandbox::Changes,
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
            grants: vec![],
            rules: EgressRules::new(
                vec![poet_sandbox::HostRule::Name(
                    Host::new("allowed.example").unwrap(),
                )],
                vec![],
                vec![],
            )
            .unwrap(),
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
            layer: false,
            seeds: vec![],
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
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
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
            [poet_sandbox::Change::file("made.txt")]
        );
        assert_eq!(run.receipt.image_digest, "ab".repeat(32));
        assert_eq!(run.receipt.grants.len(), 1);
        assert_eq!(run.receipt.grants[0].guest, "/work");
        assert_eq!(run.receipt.grants[0].access, Access::ReadWrite);
        assert_eq!(
            run.receipt.hosts,
            [poet_sandbox::HostRule::Name(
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
        let usage = poet_sandbox::Usage {
            peak_memory: Some(300 << 20),
            peak_footprint: Some(520 << 20),
            group_peak_memory: None,
            group_peak_footprint: Some(530 << 20),
            world_peak_memory: Some(40 << 20),
        };
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine {
                usage,
                ..FakeMachine::default()
            },
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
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
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
        let run = run(
            &sandbox,
            request(&place, &["write", "/work/notes.txt", "changed"]),
        )
        .unwrap();
        assert_eq!(
            run.receipt.changeset.changed,
            [poet_sandbox::Change::file("notes.txt")]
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
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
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
            let sandbox =
                Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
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
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
        let mut bad = request(&place, &["exit", "0"]);
        bad.request.grants = vec![poet_sandbox::Grant {
            host: place.project.clone(),
            guest: "/work".into(),
            access: Access::ReadOnly,
        }];
        assert!(run(&sandbox, bad).is_err());
        assert_eq!(entries(&place.copies), 0);
    }

    #[test]
    fn a_receipt_names_a_secret_and_its_hosts_but_never_holds_its_value() {
        use poet_sandbox::{Secret, SecretBinding};
        let place = place();
        let (cloner, machine, egress) = (
            DiskCloner::new(&place.copies),
            FakeMachine::default(),
            FakeEgress::default(),
        );
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
        let mut bound = request(&place, &["exit", "0"]);
        bound.request.rules = EgressRules::new(
            vec![poet_sandbox::HostRule::Name(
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
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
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
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut interrupted = request(&place, &["hang"]);
        interrupted.command.interrupted = Some(flag);
        let run = run(&sandbox, interrupted).unwrap();
        assert_eq!(run.receipt.commands[0].exit, GuestExit::Interrupted);
    }

    #[test]
    fn a_private_operation_reports_once_after_teardown() {
        use poet_sandbox::completion::{Cleanup, Operation, Outcome};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let place = place();
        with_sandbox(&place, FakeMachine::default(), |sandbox| {
            for case in ["before", "closing", "network"] {
                let mut request = world(&place);
                if case != "network" {
                    request.rules = EgressRules::default();
                }
                let flag = Arc::new(AtomicBool::new(case == "before"));
                let mut command = GuestCommand::new(["write", "/work/notes.txt", "private"]);
                command.interrupted = Some(flag.clone());
                let (operation, view) = Operation::new(17, 4);
                let resumed = view.clone();
                let report = operation.run(sandbox, request, command, || {
                    assert_eq!(case, "closing");
                    assert!(view.report().is_none());
                    flag.store(true, Ordering::SeqCst);
                });
                assert_eq!((report.id, report.revision), (17, 4));
                assert_eq!(resumed.report(), Some(report));
                assert_eq!(view.report(), Some(report));
                assert_eq!(report.cancelled, case != "network");
                match case {
                    "closing" => {
                        assert_eq!(report.outcome, Outcome::Exited(GuestExit::Code(0)));
                        assert_eq!(report.cleanup, Cleanup::Removed);
                        assert!(report.usage.is_some());
                    }
                    "before" => assert_eq!(report.outcome, Outcome::Cancelled),
                    _ => assert_eq!(report.outcome, Outcome::Refused),
                }
                if case != "closing" {
                    assert_eq!(report.cleanup, Cleanup::Unneeded);
                    assert!(report.usage.is_none());
                }
                assert_eq!(entries(&place.copies), 0);
                assert_eq!(
                    fs::read(place.project.join("notes.txt")).unwrap(),
                    b"before"
                );
            }
        });
    }

    /// A machine that records the root it was asked to boot, and boots the fake.
    #[derive(Default)]
    struct Recording {
        roots: std::sync::Mutex<Vec<PathBuf>>,
        inner: FakeMachine,
    }

    impl poet_sandbox::Machine for Recording {
        fn boot(&self, world: &poet_sandbox::World) -> Result<Box<dyn poet_sandbox::Guest>, Error> {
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
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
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

    /// A sandbox over the real copy and relay, and the fake machine.
    fn with_sandbox<T>(place: &Place, machine: FakeMachine, body: impl FnOnce(&Sandbox) -> T) -> T {
        let (cloner, egress) = (DiskCloner::new(&place.copies), FakeEgress::default());
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
        body(&sandbox)
    }

    /// A product runs several commands in one sandbox session: each sees what the one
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
            [poet_sandbox::Change::file("made.txt")]
        );
        assert_eq!(
            run.receipt.changeset.changed,
            [poet_sandbox::Change::file("notes.txt")]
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

    /// A product keeps a command of a sandbox session where it waits for its input, and starts a
    /// swarm of clones of it: each clone reads its own input, ends on its own, and has its own
    /// receipt, which names the kept state, the session's grants and the kept command, and no
    /// change; the session's own receipt holds none of the clones.
    #[test]
    fn a_swarm_of_clones_of_a_kept_command_gives_each_clone_its_own_receipt() {
        use poet_sandbox::{CloneCommand, KeepOutcome};
        let place = place();
        let run = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let KeepOutcome::Kept(source) =
                session.keep(GuestCommand::new(["wait-input"])).unwrap()
            else {
                panic!("the command was not kept");
            };
            assert_eq!(source.output, b"ready\n");
            assert_eq!(source.command, ["wait-input"]);
            let inputs = ["one", "exit 3", "lose", "two"];
            let ended = session
                .swarm(
                    &source,
                    inputs.iter().map(|i| CloneCommand::new(*i)).collect(),
                )
                .unwrap();
            assert_eq!(ended.len(), 4);
            let first = ended[0].as_ref().unwrap();
            assert_eq!(first.outcome.stdout, b"got:one");
            assert_eq!(
                first.receipt.clone_of.as_deref(),
                Some(source.digest.as_str())
            );
            assert_eq!(first.receipt.commands.len(), 1);
            assert_eq!(first.receipt.commands[0].argv, ["wait-input"]);
            assert_eq!(first.receipt.changeset, Changeset::default());
            assert!(first.receipt.grants.iter().any(|g| g.guest == "/work"));
            assert_eq!(
                ended[1].as_ref().unwrap().receipt.commands[0].exit,
                GuestExit::Code(3)
            );
            assert_eq!(
                ended[2].as_ref().unwrap_err().code(),
                ErrorCode::GuestLost,
                "a lost clone is its own error"
            );
            assert_eq!(ended[3].as_ref().unwrap().outcome.stdout, b"got:two");
            // The session goes on after its swarm.
            assert_eq!(
                session.exec(GuestCommand::new(["exit", "0"])).unwrap().exit,
                GuestExit::Code(0)
            );
            session.finish().unwrap()
        });
        assert_eq!(run.receipt.clone_of, None);
        assert_eq!(
            run.receipt.commands.len(),
            1,
            "only the session's own command"
        );
        run.workspace.delete().unwrap();
    }

    #[test]
    fn a_paced_swarm_bounds_concurrency_enforces_cooldown_and_keeps_order_and_receipts() {
        use poet_sandbox::{
            CloneCommand, CloneRun, CloneSource, ForkBudget, ForkResource, Guest, GuestCommand,
            GuestOutcome, KeepOutcome, Machine, SwarmWave, TerminalEvent, Usage, World,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        struct PacedRun {
            inner: Box<dyn CloneRun>,
            active: Arc<AtomicUsize>,
            delay: Duration,
        }
        impl CloneRun for PacedRun {
            fn wait(self: Box<Self>) -> Result<(GuestOutcome, Usage), Error> {
                std::thread::sleep(self.delay);
                let result = self.inner.wait();
                self.active.fetch_sub(1, Ordering::SeqCst);
                result
            }
            fn wait_with_changes(
                self: Box<Self>,
            ) -> Result<(GuestOutcome, Usage, Changeset), Error> {
                std::thread::sleep(self.delay);
                let result = self.inner.wait_with_changes();
                self.active.fetch_sub(1, Ordering::SeqCst);
                result
            }
        }
        struct PacedGuest {
            inner: Box<dyn Guest>,
            active: Arc<AtomicUsize>,
            peak: Arc<AtomicUsize>,
            starts: Arc<Mutex<Vec<Instant>>>,
            delay: Duration,
        }
        impl Guest for PacedGuest {
            fn check(&mut self) -> Result<poet_sandbox::GuestReport, Error> {
                self.inner.check()
            }
            fn exec(&mut self, command: &GuestCommand) -> Result<GuestOutcome, Error> {
                self.inner.exec(command)
            }
            fn terminal(
                &mut self,
                command: &GuestCommand,
                rows: u16,
                cols: u16,
                events: std::sync::mpsc::Receiver<TerminalEvent>,
            ) -> Result<GuestOutcome, Error> {
                self.inner.terminal(command, rows, cols, events)
            }
            fn keep(&mut self, command: &GuestCommand) -> Result<KeepOutcome, Error> {
                self.inner.keep(command)
            }
            fn keep_writable(&mut self, command: &GuestCommand) -> Result<KeepOutcome, Error> {
                self.inner.keep_writable(command)
            }
            fn start_clone(
                &mut self,
                source: &CloneSource,
                command: &CloneCommand,
            ) -> Result<Box<dyn CloneRun>, Error> {
                self.starts.lock().unwrap().push(Instant::now());
                let now_active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.peak.fetch_max(now_active, Ordering::SeqCst);
                match self.inner.start_clone(source, command) {
                    Ok(inner) => Ok(Box::new(PacedRun {
                        inner,
                        active: self.active.clone(),
                        delay: self.delay,
                    })),
                    Err(err) => {
                        self.active.fetch_sub(1, Ordering::SeqCst);
                        Err(err)
                    }
                }
            }
            fn stop(self: Box<Self>) -> Result<Usage, Error> {
                self.inner.stop()
            }
        }
        struct PacedMachine {
            inner: FakeMachine,
            active: Arc<AtomicUsize>,
            peak: Arc<AtomicUsize>,
            starts: Arc<Mutex<Vec<Instant>>>,
            delay: Duration,
        }
        impl Machine for PacedMachine {
            fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
                Ok(Box::new(PacedGuest {
                    inner: self.inner.boot(world)?,
                    active: self.active.clone(),
                    peak: self.peak.clone(),
                    starts: self.starts.clone(),
                    delay: self.delay,
                }))
            }
        }

        let place = place();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let starts = Arc::new(Mutex::new(Vec::new()));
        let machine = PacedMachine {
            inner: FakeMachine::default(),
            active: active.clone(),
            peak: peak.clone(),
            starts: starts.clone(),
            delay: Duration::from_millis(8),
        };
        let (cloner, egress) = (DiskCloner::new(&place.copies), FakeEgress::default());
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
        let mut session = sandbox.open(world(&place)).unwrap();
        session.set_fork_budget(ForkBudget {
            forks: Some(2),
            ..ForkBudget::default()
        });
        let KeepOutcome::Kept(source) = session.keep(GuestCommand::new(["wait-input"])).unwrap()
        else {
            panic!("expected kept source");
        };

        // A wave of 3 exceeds ForkBudget { forks: Some(2) } before starting anything.
        let too_wide = SwarmWave::new(3, Duration::from_millis(4)).unwrap();
        let refused = session
            .swarm_paced(
                &source,
                ["a", "b", "c", "d"]
                    .into_iter()
                    .map(CloneCommand::new)
                    .collect(),
                too_wide,
            )
            .unwrap_err();
        assert_eq!(over_budget(refused), (ForkResource::Forks, 2, 3));
        assert!(starts.lock().unwrap().is_empty());

        // A wave of 2 with 10ms cooldown fits within ForkBudget { forks: Some(2) } across 6 clones.
        let wave = SwarmWave::new(2, Duration::from_millis(10)).unwrap();
        let inputs = ["c0", "c1", "lose", "c3", "exit 4", "c5"];
        let started = Instant::now();
        let ended = session
            .swarm_paced(
                &source,
                inputs.iter().map(|i| CloneCommand::new(*i)).collect(),
                wave,
            )
            .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(ended.len(), 6);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(
            peak.load(Ordering::SeqCst) <= 2,
            "peak concurrency exceeded wave cap: {}",
            peak.load(Ordering::SeqCst)
        );
        assert!(
            elapsed >= Duration::from_millis(20),
            "expected wave cooldown + completion spacing, got {elapsed:?}"
        );
        assert_eq!(ended[0].as_ref().unwrap().outcome.stdout, b"got:c0");
        assert_eq!(ended[1].as_ref().unwrap().outcome.stdout, b"got:c1");
        assert_eq!(ended[2].as_ref().unwrap_err().code(), ErrorCode::GuestLost);
        assert_eq!(ended[3].as_ref().unwrap().outcome.stdout, b"got:c3");
        assert_eq!(
            ended[4].as_ref().unwrap().receipt.commands[0].exit,
            GuestExit::Code(4)
        );
        assert_eq!(ended[5].as_ref().unwrap().outcome.stdout, b"got:c5");
        assert_eq!(
            ended[5].as_ref().unwrap().receipt.clone_of.as_deref(),
            Some(source.digest.as_str())
        );

        session.finish().unwrap().workspace.delete().unwrap();
    }

    #[test]
    fn a_swarm_with_custom_admission_composes_external_gates_and_handles_edge_cases() {
        use poet_sandbox::{Admission, CloneCommand, SwarmAdmission, SwarmWave, WavePacer};
        use std::time::{Duration, Instant};

        struct CustomGate {
            inner: WavePacer,
            admits: usize,
            finishes: usize,
        }
        impl SwarmAdmission for CustomGate {
            fn max_in_flight(&self) -> Option<usize> {
                self.inner.max_in_flight()
            }
            fn try_admit(&mut self, now: Instant) -> Admission {
                let d = self.inner.try_admit(now);
                if d == Admission::Admit {
                    self.admits += 1;
                }
                d
            }
            fn finish(&mut self, now: Instant) {
                self.finishes += 1;
                self.inner.finish(now);
            }
        }

        struct SaturatedGate;
        impl SwarmAdmission for SaturatedGate {
            fn max_in_flight(&self) -> Option<usize> {
                Some(1)
            }
            fn try_admit(&mut self, _now: Instant) -> Admission {
                Admission::Full
            }
            fn finish(&mut self, _now: Instant) {}
        }

        let place = place();
        with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let source = kept(&mut session);

            let mut gate = CustomGate {
                inner: WavePacer::new(SwarmWave::new(2, Duration::ZERO).unwrap()),
                admits: 0,
                finishes: 0,
            };
            assert!(session
                .swarm_with_admission(&source, vec![], &mut gate)
                .unwrap()
                .is_empty());
            assert_eq!((gate.admits, gate.finishes), (0, 0));

            let ended = session
                .swarm_with_admission(
                    &source,
                    vec![
                        CloneCommand::new("one"),
                        CloneCommand::new("lose"),
                        CloneCommand::new("two"),
                    ],
                    &mut gate,
                )
                .unwrap();
            assert_eq!(ended.len(), 3);
            assert_eq!((gate.admits, gate.finishes), (3, 3));
            assert_eq!(ended[0].as_ref().unwrap().outcome.stdout, b"got:one");
            assert_eq!(ended[1].as_ref().unwrap_err().code(), ErrorCode::GuestLost);
            assert_eq!(ended[2].as_ref().unwrap().outcome.stdout, b"got:two");

            // A pre-saturated external gate fails cleanly with fork_budget_exceeded and keeps session open.
            let mut saturated = SaturatedGate;
            let err = session
                .swarm_with_admission(&source, vec![CloneCommand::new("x")], &mut saturated)
                .unwrap_err();
            assert_eq!(err.code(), ErrorCode::ForkBudgetExceeded);
            assert_eq!(
                session.exec(GuestCommand::new(["exit", "0"])).unwrap().exit,
                GuestExit::Code(0)
            );
            session.finish().unwrap().workspace.delete().unwrap();
        });
    }

    #[test]
    fn writable_swarm_and_adopted_changes_stay_in_each_clones_receipt() {
        use poet_sandbox::{Adoption, Change, CloneCommand, ForkRequest, KeepOutcome};
        let place = place();
        let run = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let KeepOutcome::Kept(source) = session
                .keep_writable(GuestCommand::new(["wait-input"]))
                .unwrap()
            else {
                panic!("expected a kept source");
            };
            let results = session
                .swarm(
                    &source,
                    vec![CloneCommand::new("one"), CloneCommand::new("two")],
                )
                .unwrap();
            assert_eq!(results.len(), 2);
            for (end, name) in results.into_iter().zip(["one", "two"]) {
                let receipt = end.unwrap().receipt;
                assert_eq!(receipt.changeset.added, [Change::file(name)]);
                assert_eq!(receipt.clone_of.as_ref(), Some(&source.digest));
            }
            let fork = session.fork(&source, ForkRequest::new("three")).unwrap();
            let Adoption::Matched(end) = session.adopt(fork, b"three").unwrap() else {
                panic!("expected a matched fork");
            };
            assert_eq!(end.receipt.changeset.added, [Change::file("three")]);
            session.finish().unwrap()
        });
        assert_eq!(run.receipt.changeset, Changeset::default());
        run.workspace.delete().unwrap();
    }

    /// A command that ends before it waits is not kept, and a tier with no clones refuses with
    /// `tier_unsupported`; neither ends the sandbox session.
    #[test]
    fn a_command_not_kept_or_a_tier_without_clones_leaves_the_session_open() {
        use poet_sandbox::{KeepOutcome, TierFeature};
        let place = place();
        with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let ended = session.keep(GuestCommand::new(["exit", "4"])).unwrap();
            assert!(matches!(ended, KeepOutcome::Ended(o) if o.exit == GuestExit::Code(4)));
            assert!(session.exec(GuestCommand::new(["exit", "0"])).is_ok());
            session.finish().unwrap().workspace.delete().unwrap();
        });
        let no_clones = FakeMachine {
            no_clones: true,
            ..FakeMachine::default()
        };
        with_sandbox(&place, no_clones, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            match session.keep(GuestCommand::new(["wait-input"])) {
                Err(Error::TierUnsupported { feature, .. }) => {
                    assert_eq!(feature, TierFeature::Clones)
                }
                other => panic!("{other:?}"),
            }
            assert!(session.exec(GuestCommand::new(["exit", "0"])).is_ok());
            session.finish().unwrap().workspace.delete().unwrap();
        });
    }

    /// Keeps `wait-input` in `session`, the source of its forks.
    fn kept(session: &mut poet_sandbox::Session) -> poet_sandbox::CloneSource {
        match session.keep(GuestCommand::new(["wait-input"])).unwrap() {
            poet_sandbox::KeepOutcome::Kept(source) => source,
            other => panic!("the command was not kept: {other:?}"),
        }
    }

    #[test]
    fn speculative_reads_require_the_same_call_grant_and_input_revisions() {
        use poet_sandbox::prediction::{Effect, Evidence, Pending};
        use poet_sandbox::ForkRequest;
        use std::sync::atomic::Ordering;

        let place = place();
        let machine = FakeMachine::default();
        let clones = machine.clones.clone();
        let run = with_sandbox(&place, machine, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let source = kept(&mut session);
            let evidence = Evidence {
                grant: 5,
                inputs: [("a".into(), 1)].into(),
            };
            let current = |call: &[u8]| (call == b"read a").then(|| evidence.clone());
            let request = || ForkRequest::new("read a");
            for effect in [Effect::PrivateEdit, Effect::External] {
                assert!(
                    Pending::start(&mut session, &source, request(), effect, current)
                        .unwrap()
                        .is_none()
                );
            }
            assert!(
                Pending::start(&mut session, &source, request(), Effect::Read, |_| None)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(clones.load(Ordering::SeqCst), 0);
            for case in [
                "edit", "grant", "revoke", "wrong", "external", "drop", "hit",
            ] {
                let pending =
                    Pending::start(&mut session, &source, request(), Effect::Read, current)
                        .unwrap()
                        .unwrap();
                if case == "drop" {
                    drop(pending);
                } else {
                    let mut reviews = 0;
                    let call: &[u8] = if case == "wrong" {
                        b"read b"
                    } else {
                        b"read a"
                    };
                    let effect = if case == "external" {
                        Effect::External
                    } else {
                        Effect::Read
                    };
                    let answer = pending
                        .adopt(call, effect, |accepted| {
                            assert_eq!(accepted, b"read a");
                            reviews += 1;
                            let mut now = evidence.clone();
                            match case {
                                "edit" => now.inputs = [("a".into(), 2)].into(),
                                "grant" => now.grant += 1,
                                "revoke" if reviews == 2 => return None,
                                _ => {}
                            }
                            Some(now)
                        })
                        .unwrap();
                    if case == "hit" {
                        assert_eq!(reviews, 2);
                        assert_eq!(answer.unwrap().outcome.stdout, b"got:read a");
                    } else {
                        assert!(answer.is_none());
                    }
                }
                assert!(session.forks().is_empty());
                assert_eq!(clones.load(Ordering::SeqCst), 0);
            }
            session.finish().unwrap()
        });
        assert!(run.receipt.changeset.is_empty());
        assert!(run.receipt.decisions.is_empty());
        run.workspace.delete().unwrap();
    }

    /// A session tree: a fork's result is given only for the real call it predicted, byte for
    /// byte, with its own receipt; a fork of another call is a miss and is stopped; adopting
    /// changes nothing in the session, so a second fork of the same source is still adoptable;
    /// the session's own receipt holds none of the forks.
    #[test]
    fn a_fork_is_adopted_only_for_the_exact_call_it_predicted() {
        use poet_sandbox::{Adoption, ForkRequest, Miss};
        let place = place();
        let machine = FakeMachine::default();
        let clones = machine.clones.clone();
        let run = with_sandbox(&place, machine, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let source = kept(&mut session);
            let read = session.fork(&source, ForkRequest::new("read a")).unwrap();
            let list = session.fork(&source, ForkRequest::new("list b")).unwrap();
            let other = session.fork(&source, ForkRequest::new("read c")).unwrap();
            assert_eq!(session.forks(), [read, list, other]);
            assert_eq!(clones.load(std::sync::atomic::Ordering::SeqCst), 3);
            let Adoption::Matched(end) = session.adopt(read, b"read a").unwrap() else {
                panic!("the exact call missed");
            };
            assert_eq!(end.outcome.stdout, b"got:read a");
            assert_eq!(
                end.receipt.clone_of.as_deref(),
                Some(source.digest.as_str())
            );
            assert_eq!(end.receipt.commands[0].argv, ["wait-input"]);
            assert_eq!(end.receipt.changeset, Changeset::default());
            // One byte more is another call.
            assert_eq!(
                session.adopt(list, b"list b\n").unwrap(),
                Adoption::Missed(Miss::Call)
            );
            // The first adoption changed nothing, so the third fork still stands.
            assert!(matches!(
                session.adopt(other, b"read c").unwrap(),
                Adoption::Matched(end) if end.outcome.stdout == b"got:read c"
            ));
            assert!(session.forks().is_empty());
            // The fork that missed was told to stop; the session waits for it later.
            assert_eq!(clones.load(std::sync::atomic::Ordering::SeqCst), 1);
            session.finish().unwrap()
        });
        assert_eq!(clones.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(run.receipt.clone_of, None);
        assert!(run.receipt.commands.is_empty(), "no fork is the session's");
        run.workspace.delete().unwrap();
    }

    /// A command run in the session after its source was kept makes a fork stale: one started
    /// before it misses as `stale` even for the exact call, and a new fork of the old source is
    /// refused with `fork_stale` until the command is kept again.
    #[test]
    fn a_fork_from_before_the_sessions_last_command_is_stale() {
        use poet_sandbox::{Adoption, ForkRequest, Miss};
        let place = place();
        with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let source = kept(&mut session);
            let early = session.fork(&source, ForkRequest::new("read a")).unwrap();
            session
                .exec(GuestCommand::new(["write", "/work/made.txt", "x"]))
                .unwrap();
            assert_eq!(
                session.adopt(early, b"read a").unwrap(),
                Adoption::Missed(Miss::Stale)
            );
            assert_eq!(
                session
                    .fork(&source, ForkRequest::new("read a"))
                    .unwrap_err()
                    .code(),
                ErrorCode::ForkStale
            );
            let again = kept(&mut session);
            let fork = session.fork(&again, ForkRequest::new("read a")).unwrap();
            assert!(matches!(
                session.adopt(fork, b"read a").unwrap(),
                Adoption::Matched(_)
            ));
            session.finish().unwrap().workspace.delete().unwrap();
        });
    }

    /// Discarding forks stops them together and gives nothing of them; an id the session does
    /// not hold refuses the whole call with `fork_unknown` and stops none; finishing or dropping a
    /// session stops the forks it still holds.
    #[test]
    fn discarded_forks_are_stopped_and_a_session_stops_its_forks_when_it_ends() {
        use poet_sandbox::ForkRequest;
        use std::sync::atomic::Ordering;
        let place = place();
        let machine = FakeMachine::default();
        let clones = machine.clones.clone();
        with_sandbox(&place, machine, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let source = kept(&mut session);
            let forks: Vec<_> = (0..4)
                .map(|n| {
                    session
                        .fork(&source, ForkRequest::new(format!("call {n}")))
                        .unwrap()
                })
                .collect();
            let error = session.discard(&[forks[0], forks[0]]).unwrap_err();
            assert_eq!(error.code(), ErrorCode::ForkUnknown);
            assert_eq!(session.forks().len(), 4, "a refused discard stops none");
            session.discard(&forks[..2]).unwrap();
            assert_eq!(clones.load(Ordering::SeqCst), 2);
            assert_eq!(
                session.adopt(forks[0], b"call 0").unwrap_err().code(),
                ErrorCode::ForkUnknown
            );
            session.finish().unwrap().workspace.delete().unwrap();
        });
        assert_eq!(clones.load(Ordering::SeqCst), 0, "finish stopped the rest");
        let machine = FakeMachine {
            clones: clones.clone(),
            ..FakeMachine::default()
        };
        with_sandbox(&place, machine, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let source = kept(&mut session);
            session.fork(&source, ForkRequest::new("x")).unwrap();
            drop(session);
        });
        assert_eq!(clones.load(Ordering::SeqCst), 0);
    }

    /// The resource, limit and want of a refusal by the fork budget, or a panic.
    fn over_budget(error: poet_sandbox::Error) -> (poet_sandbox::ForkResource, u64, u64) {
        match error {
            poet_sandbox::Error::ForkBudgetExceeded {
                resource,
                limit,
                wanted,
            } => (resource, limit, wanted),
            other => panic!("not a refusal by the budget: {other}"),
        }
    }

    /// A fork past the count or the processors of the session's budget is refused before it
    /// starts, and the forks held go on; a missed fork counts until a discard waits for it, and
    /// then there is room again. A world of two processors charges each fork two.
    #[test]
    fn a_fork_past_the_count_or_the_processors_of_the_budget_is_refused() {
        use poet_sandbox::{Adoption, ForkBudget, ForkRequest, ForkResource};
        use std::sync::atomic::Ordering;
        let place = place();
        let machine = FakeMachine::default();
        let clones = machine.clones.clone();
        with_sandbox(&place, machine.clone(), |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            session.set_fork_budget(ForkBudget {
                forks: Some(2),
                ..ForkBudget::default()
            });
            let source = kept(&mut session);
            let a = session.fork(&source, ForkRequest::new("a")).unwrap();
            let pair = || {
                vec![
                    poet_sandbox::CloneCommand::new("a"),
                    poet_sandbox::CloneCommand::new("b"),
                ]
            };
            let mut altered = source.clone();
            altered.memory = altered.memory.wrapping_add(1);
            assert_eq!(
                session.swarm(&altered, pair()).unwrap_err().code(),
                ErrorCode::ForkStale
            );
            assert_eq!(
                over_budget(session.swarm(&source, pair()).unwrap_err()),
                (ForkResource::Forks, 2, 3)
            );
            assert_eq!(clones.load(Ordering::SeqCst), 1);
            let b = session.fork(&source, ForkRequest::new("b")).unwrap();
            let refused = session.fork(&source, ForkRequest::new("c")).unwrap_err();
            assert_eq!(refused.code(), ErrorCode::ForkBudgetExceeded);
            assert_eq!(over_budget(refused), (ForkResource::Forks, 2, 3));
            assert_eq!(clones.load(Ordering::SeqCst), 2, "nothing was started");
            assert_eq!(session.forks(), [a, b], "the forks held go on");
            assert!(matches!(
                session.adopt(a, b"other").unwrap(),
                Adoption::Missed(_)
            ));
            let refused = session.fork(&source, ForkRequest::new("c")).unwrap_err();
            assert_eq!(
                over_budget(refused),
                (ForkResource::Forks, 2, 3),
                "a missed fork counts until it is waited for"
            );
            session.discard(&[]).unwrap();
            session.fork(&source, ForkRequest::new("c")).unwrap();
            session.finish().unwrap().workspace.delete().unwrap();
        });
        with_sandbox(&place, machine, |sandbox| {
            let mut session = sandbox
                .open(Request {
                    cpus: 2,
                    ..world(&place)
                })
                .unwrap();
            session.set_fork_budget(ForkBudget {
                processors: Some(3),
                ..ForkBudget::default()
            });
            let source = kept(&mut session);
            session.fork(&source, ForkRequest::new("a")).unwrap();
            let refused = session.fork(&source, ForkRequest::new("b")).unwrap_err();
            assert_eq!(over_budget(refused), (ForkResource::Processors, 3, 4));
            session.finish().unwrap().workspace.delete().unwrap();
        });
        assert_eq!(clones.load(Ordering::SeqCst), 0);
    }

    /// A fork runs at background priority unless its request names another, so a guess yields
    /// the processors to the work someone waits for.
    #[test]
    fn a_fork_runs_at_background_priority_unless_its_request_names_another() {
        use poet_sandbox::{ClonePriority, ForkRequest};
        let place = place();
        let machine = FakeMachine::default();
        let priorities = machine.priorities.clone();
        with_sandbox(&place, machine, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            let source = kept(&mut session);
            session.fork(&source, ForkRequest::new("a")).unwrap();
            session
                .fork(
                    &source,
                    ForkRequest {
                        priority: ClonePriority::Normal,
                        ..ForkRequest::new("b")
                    },
                )
                .unwrap();
            session.finish().unwrap().workspace.delete().unwrap();
        });
        assert_eq!(
            *priorities.lock().unwrap(),
            [ClonePriority::Background, ClonePriority::Normal]
        );
    }

    /// A fork is charged the memory its source keeps until a fork of the session has ended, then
    /// the largest peak footprint a fork held, so the same budget holds more forks once the
    /// session has seen what they hold.
    #[test]
    fn a_forks_memory_charge_starts_at_its_source_and_falls_to_what_forks_held() {
        use poet_sandbox::{Adoption, ForkBudget, ForkRequest, ForkResource, Usage};
        let place = place();
        let machine = FakeMachine {
            usage: Usage {
                peak_footprint: Some(256 << 10),
                ..Usage::default()
            },
            ..FakeMachine::default()
        };
        with_sandbox(&place, machine, |sandbox| {
            let mut session = sandbox.open(world(&place)).unwrap();
            session.set_fork_budget(ForkBudget {
                memory: Some(2 << 20),
                ..ForkBudget::default()
            });
            let source = kept(&mut session);
            assert_eq!(source.memory, 1 << 20);
            let first = session.fork(&source, ForkRequest::new("a")).unwrap();
            session.fork(&source, ForkRequest::new("b")).unwrap();
            let refused = session.fork(&source, ForkRequest::new("c")).unwrap_err();
            assert_eq!(
                over_budget(refused),
                (ForkResource::Memory, 2 << 20, 3 << 20)
            );
            assert!(matches!(
                session.adopt(first, b"a").unwrap(),
                Adoption::Matched(_)
            ));
            for call in ["c", "d", "e", "f", "g", "h", "i"] {
                session.fork(&source, ForkRequest::new(call)).unwrap();
            }
            let refused = session.fork(&source, ForkRequest::new("j")).unwrap_err();
            assert_eq!(
                over_budget(refused),
                (ForkResource::Memory, 2 << 20, 9 * (256 << 10))
            );
            session.finish().unwrap().workspace.delete().unwrap();
        });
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

    /// What the project ignores stays out of the review and is not applied: a build's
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
            [poet_sandbox::Change::file("src.rs")]
        );
        assert_eq!(
            run.ignored.added,
            [poet_sandbox::Change::file("target/app")]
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
    /// hides nothing, and its change to `.gitignore` is reviewed.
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
            [poet_sandbox::Change::file("secret.rs")]
        );
        assert_eq!(
            run.receipt.changeset.changed,
            [poet_sandbox::Change::file(".gitignore")]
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
            [poet_sandbox::Change::file("dist/app.js")]
        );
        run.apply().unwrap();
        assert!(place.project.join("dist/app.js").exists());
    }

    /// Every command gets the non-interactive defaults, and its own variables win.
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
        for (name, value) in poet_sandbox::NON_INTERACTIVE {
            assert!(
                lines.contains(&format!("{name}={value}").as_str()),
                "{text}"
            );
        }
        // The command's own comes after the default, so the guest takes it.
        let pagers: Vec<&&str> = lines.iter().filter(|l| l.starts_with("PAGER=")).collect();
        assert_eq!(pagers.last().map(|l| **l), Some("PAGER=less"), "{text}");
    }

    /// A product reads a command's output as it comes, through a sink.
    #[test]
    fn a_product_reads_a_commands_output_as_it_comes() {
        use std::sync::{Arc, Mutex};
        let place = place();
        let seen: Arc<Mutex<Vec<u8>>> = Arc::default();
        let into = seen.clone();
        let (outcome, _run) = with_sandbox(&place, FakeMachine::default(), |sandbox| {
            let mut command = GuestCommand::new(["exit", "0", "hello"]);
            command.output = Some(poet_sandbox::OutputSink::new(move |stream, data| {
                if stream == poet_sandbox::Stream::Stdout {
                    into.lock().unwrap().extend_from_slice(data);
                }
            }));
            sandbox.run(world(&place), command).unwrap()
        });
        assert_eq!(outcome.stdout, b"hello");
        assert_eq!(*seen.lock().unwrap(), b"hello");
    }
}

/// What a product does to run a program in the native sandbox: a request, one
/// start, a service it stops, and the GPU grant it reports. The fake confiner checks the request as
/// the core does; the real ones are in `poet-sandbox-appsandbox` and `poet-sandbox-landlock`.
mod native {
    use poet_proc::{Service, ServiceState};
    use poet_sandbox::{Confiner, ErrorCode, GpuGrant, SocketGrant, MAX_SOCKET_PATH_BYTES};
    use poet_sandbox_testkit::native::sleeping_program;
    use poet_sandbox_testkit::FakeConfiner;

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
        assert!(stopped.peak_memory.is_some_and(|bytes| bytes > 0));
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
    /// with the grant that says whether a program without one is kept from making one.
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

/// What a product does to give a guest a toolchain: name the pack, let potion's installer build it
/// in an install world (potion's fake world here; `poet-sandbox-install`'s for real), keep it as a disk
/// image, lock it beside the policy, and mount it.
#[cfg(unix)]
mod toolchains {
    use std::fs;

    use poet_sandbox_packs::testkit::{Behaviour, FakeWorld};
    use poet_sandbox_packs::{lock_path, read_lock, PackRef, Packs};
    use poet_sandbox_testkit::FakeDiskWriter;

    fn node_files() -> Vec<(String, Vec<u8>)> {
        vec![("bin/node".to_string(), b"#!/bin/sh\necho v26\n".to_vec())]
    }

    #[test]
    fn an_interrupt_while_a_pack_image_is_written_keeps_nothing() {
        let home = tempfile::tempdir().unwrap();
        let interrupted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let packs = Packs::new(home.path().join("toolchains")).with_interrupt(interrupted);
        let lock = lock_path(&home.path().join("poet-sandbox.toml"));
        let error = packs
            .ensure(
                &PackRef::parse("node@26.14.0").unwrap(),
                Some(&lock),
                Some(&FakeWorld::new(Behaviour::Writes(node_files()))),
                &poet_sandbox_image::CarboyWriter,
                &|_| {},
            )
            .expect_err("an error");
        assert_eq!(error.code(), "interrupted");
        let left: Vec<_> = fs::read_dir(home.path().join("toolchains"))
            .unwrap()
            .flatten()
            .collect();
        assert!(left.is_empty(), "no image was kept: {left:?}");
        assert!(!lock.exists(), "nothing was locked");
    }

    #[test]
    fn a_pack_is_installed_once_locked_checked_and_given_to_a_run() {
        use poet_sandbox::{EgressRules, GuestCommand, Request, Sandbox};
        let home = tempfile::tempdir().unwrap();
        let packs = Packs::new(home.path().join("toolchains"));
        let lock = lock_path(&home.path().join("poet-sandbox.toml"));
        let node = PackRef::parse("node@26.14.0").unwrap();
        let world = FakeWorld::new(Behaviour::Writes(node_files()));
        let writer = FakeDiskWriter::default();
        let ready = packs
            .ensure(&node, Some(&lock), Some(&world), &writer, &|_| {})
            .unwrap();
        let again = packs
            .ensure(&node, Some(&lock), Some(&world), &writer, &|_| {})
            .unwrap();
        assert_eq!(again, ready);
        assert_eq!(world.plans().len(), 1, "installed once");
        assert!(read_lock(&lock)
            .unwrap()
            .find(poet_sandbox_packs::Kind::Node, std::env::consts::ARCH)
            .is_some());
        packs
            .check_in_background(std::slice::from_ref(&ready))
            .wait()
            .unwrap();

        // A run mounts it read-only, with its bin first on PATH, and its receipt names it.
        let project = home.path().join("project");
        let image = home.path().join("image");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(image.join("etc")).unwrap();
        let cloner = poet_sandbox_clone::DiskCloner::new(home.path().join("copies"));
        let machine = poet_sandbox_testkit::FakeMachine::default();
        let egress = poet_sandbox_testkit::FakeEgress::default();
        let sandbox = Sandbox::new(&cloner, &machine, &egress, poet_sandbox_testkit::FAKE_BUILD);
        let request = Request {
            source: project,
            grants: vec![],
            rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
            memory_mib: 256,
            cpus: 1,
            review: vec![],
            skip: vec![],
            skip_ignored: false,
            ports: vec![],
            proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
            root_image: poet_sandbox::RootImage {
                image: std::path::PathBuf::from("/root.img"),
                image_digest: "ab".repeat(32),
            },
            terminal: false,
            layer: false,
            seeds: vec![],
            toolchains: vec![ready.mount()],
        };
        let (outcome, run) = sandbox.run(request, GuestCommand::new(["env"])).unwrap();
        let env = String::from_utf8(outcome.stdout).unwrap();
        assert!(
            env.lines()
                .any(|l| l.starts_with("PATH=/toolchains/node/bin:")),
            "{env}"
        );
        // The pack is a disk: the guest reports it as a read-only mount, and the receipt names both
        // digests, potion's and the image's.
        assert!(run
            .receipt
            .checks
            .mounts
            .iter()
            .any(|(path, read_only)| path == "/toolchains/node" && *read_only));
        assert_eq!(run.receipt.toolchains[0].digest, ready.digest);
        assert_eq!(run.receipt.toolchains[0].image_digest, ready.image_digest);
    }
}

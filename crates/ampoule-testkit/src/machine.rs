//! A fake machine: guests that run nothing real and fail on demand.

use std::fs;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ampoule_sandbox::{
    Access, CloneCommand, ClonePriority, CloneRun, CloneSource, Error, Grant, Guest, GuestCommand,
    GuestExit, GuestOutcome, GuestReport, KeepOutcome, Machine, Mount, Stream, TierFeature, Usage,
    World, OUTPUT_LIMIT,
};
use sequester::NotStarted;

/// The build the fake's agent reports.
pub const FAKE_BUILD: &str = "fake-agent 1";

/// A [`Machine`] whose guests run a few made-up programs, and can be made to fail:
///
/// | Program | Arguments | Does |
/// |---|---|---|
/// | `exit` | code, then optionally standard output and standard error | exits with the code |
/// | `write` | path, text | writes the file, in a read-write grant, and exits 0; exits 1 in a read-only one |
/// | `cat` | path | writes the file's content, and exits 0 |
/// | `flood` | bytes | writes that many `x` to standard output, cut at the limit |
/// | `hang` | | runs until its time limit or its interruption |
/// | `env` | | writes each of its variables as `NAME=VALUE` and a newline, in order |
/// | `terminal-echo` (on a terminal) | | reads a line, then writes `got:LINE` and the terminal's rows and columns |
/// | `speak` | | writes `first` and a newline to the sink, then runs as `hang` |
/// | `late` | path, milliseconds | runs as `hang` for that long, then writes `late` to the file |
/// | `wait-input` (kept) | | writes `ready` and waits for its standard input: [`Guest::keep`] keeps it |
/// | anything else | | is not found |
///
/// A clone of a kept `wait-input` writes `got:` and its input, and exits 0; with the input
/// `exit N` it exits N, and with `lose` it is lost. A clone whose interruption is set when it is
/// waited for is interrupted. [`FakeMachine::clones`] counts the clones started and not yet
/// waited for, and [`FakeMachine::priorities`] lists the priority of each clone started.
#[derive(Debug, Clone, Default)]
pub struct FakeMachine {
    /// A network interface that the guest claims to have.
    pub interface: Option<String>,
    /// A mount that no grant allows, which the guest claims to have.
    pub extra_mount: Option<String>,
    /// The build the guest reports, instead of [`FAKE_BUILD`].
    pub build: Option<String>,
    /// The machine cannot boot a guest.
    pub cannot_boot: bool,
    /// The guest is lost at its first command.
    pub loses_guest: bool,
    /// What the guest reports, when it stops, of the memory its world held.
    pub usage: Usage,
    /// The guest keeps no world for clones, as a tier without them refuses.
    pub no_clones: bool,
    /// The clones started and not yet waited for, shared by every copy of this machine and its
    /// guests.
    pub clones: Arc<AtomicUsize>,
    /// The priority of every clone started, in order, shared as [`FakeMachine::clones`] is.
    pub priorities: Arc<Mutex<Vec<ClonePriority>>>,
}

/// The tier a fake guest names when it refuses.
pub const FAKE_TIER: &str = "fake";

impl Machine for FakeMachine {
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
        if self.cannot_boot {
            return Err(Error::SandboxUnavailable {
                missing: "a hypervisor".to_string(),
                source: io::Error::other("cannot boot"),
            });
        }
        Ok(Box::new(FakeGuest {
            machine: self.clone(),
            grants: world.grants.clone(),
            mounts: world.expected_mounts(),
        }))
    }
}

struct FakeGuest {
    machine: FakeMachine,
    grants: Vec<Grant>,
    /// Every mount the world asks for: its grants, its disks and its overlay.
    mounts: Vec<Grant>,
}

impl FakeGuest {
    /// The host path of a guest path inside a grant, and the grant.
    fn resolve(&self, path: &str) -> Option<(std::path::PathBuf, &Grant)> {
        self.grants.iter().find_map(|grant| {
            let rest = path.strip_prefix(&grant.guest)?.strip_prefix('/')?;
            Some((grant.host.join(rest), grant))
        })
    }
}

fn arg(command: &GuestCommand, index: usize) -> String {
    command
        .argv
        .get(index)
        .map(|a| a.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Guest for FakeGuest {
    fn check(&mut self) -> Result<GuestReport, Error> {
        let mut mounts: Vec<Mount> = self
            .mounts
            .iter()
            .map(|grant| Mount {
                path: grant.guest.clone(),
                read_only: grant.access == Access::ReadOnly,
            })
            .collect();
        if let Some(path) = &self.machine.extra_mount {
            mounts.push(Mount {
                path: path.clone(),
                read_only: false,
            });
        }
        Ok(GuestReport {
            build: self
                .machine
                .build
                .clone()
                .unwrap_or_else(|| FAKE_BUILD.to_string()),
            interfaces: self.machine.interface.iter().cloned().collect(),
            mounts,
        })
    }

    fn exec(&mut self, command: &GuestCommand) -> Result<GuestOutcome, Error> {
        if self.machine.loses_guest {
            return Err(Error::GuestLost(io::Error::other("the guest ended")));
        }
        let done = |exit, stdout: Vec<u8>, stderr: Vec<u8>, truncated| {
            if let Some(sink) = &command.output {
                for (stream, data) in [(Stream::Stdout, &stdout), (Stream::Stderr, &stderr)] {
                    if !data.is_empty() {
                        sink.write(stream, data);
                    }
                }
            }
            Ok(GuestOutcome {
                exit,
                stdout,
                stderr,
                truncated,
            })
        };
        match arg(command, 0).as_str() {
            "exit" => {
                let code = arg(command, 1).parse().unwrap_or(0);
                done(
                    GuestExit::Code(code),
                    arg(command, 2).into_bytes(),
                    arg(command, 3).into_bytes(),
                    false,
                )
            }
            "write" => match self.resolve(&arg(command, 1)) {
                Some((path, grant)) if grant.access == Access::ReadWrite => {
                    match fs::write(path, arg(command, 2)) {
                        Ok(()) => done(GuestExit::Code(0), vec![], vec![], false),
                        Err(e) => done(
                            GuestExit::Code(1),
                            vec![],
                            e.to_string().into_bytes(),
                            false,
                        ),
                    }
                }
                _ => done(GuestExit::Code(1), vec![], b"read-only".to_vec(), false),
            },
            "env" => {
                let lines: String = command
                    .env
                    .iter()
                    .map(|(name, value)| {
                        format!("{}={}\n", name.to_string_lossy(), value.to_string_lossy())
                    })
                    .collect();
                done(GuestExit::Code(0), lines.into_bytes(), vec![], false)
            }
            "cat" => match self
                .resolve(&arg(command, 1))
                .map(|(path, _)| fs::read(path))
            {
                Some(Ok(bytes)) => done(GuestExit::Code(0), bytes, vec![], false),
                _ => done(GuestExit::Code(1), vec![], b"no such file".to_vec(), false),
            },
            program @ ("hang" | "speak" | "late") => {
                // Runs until its time limit or its interruption, as a real command would.
                if program == "speak" {
                    if let Some(sink) = &command.output {
                        sink.write(Stream::Stdout, b"first\n");
                    }
                }
                let late = (program == "late").then(|| {
                    let ms: u64 = arg(command, 2).parse().unwrap_or(0);
                    (arg(command, 1), std::time::Duration::from_millis(ms))
                });
                let started = std::time::Instant::now();
                loop {
                    if let Some((path, delay)) = &late {
                        if started.elapsed() >= *delay {
                            return match self.resolve(path) {
                                Some((file, grant)) if grant.access == Access::ReadWrite => {
                                    let _ = fs::write(file, "late");
                                    done(GuestExit::Code(0), vec![], vec![], false)
                                }
                                _ => done(GuestExit::Code(1), vec![], vec![], false),
                            };
                        }
                    }
                    if command
                        .interrupted
                        .as_ref()
                        .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::SeqCst))
                    {
                        return done(GuestExit::Interrupted, vec![], vec![], false);
                    }
                    if command
                        .timeout
                        .is_some_and(|limit| started.elapsed() >= limit)
                    {
                        return done(GuestExit::TimedOut, vec![], vec![], false);
                    }
                    if started.elapsed() >= std::time::Duration::from_secs(30) {
                        return done(GuestExit::Code(0), vec![], vec![], false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            "flood" => {
                let wanted: usize = arg(command, 1).parse().unwrap_or(0);
                let kept = wanted.min(OUTPUT_LIMIT);
                done(
                    GuestExit::Code(0),
                    vec![b'x'; kept],
                    vec![],
                    wanted > OUTPUT_LIMIT,
                )
            }
            _ => done(
                GuestExit::NotStarted(NotStarted::NotFound),
                vec![],
                vec![],
                false,
            ),
        }
    }

    fn terminal(
        &mut self,
        command: &GuestCommand,
        rows: u16,
        cols: u16,
        events: std::sync::mpsc::Receiver<ampoule_sandbox::TerminalEvent>,
    ) -> Result<GuestOutcome, Error> {
        use ampoule_sandbox::TerminalEvent;
        if self.machine.loses_guest {
            return Err(Error::GuestLost(io::Error::other("the guest ended")));
        }
        if arg(command, 0) != "terminal-echo" {
            return Ok(GuestOutcome {
                exit: GuestExit::NotStarted(NotStarted::NotFound),
                stdout: vec![],
                stderr: vec![],
                truncated: false,
            });
        }
        // Reads one line from the terminal, then writes it back and the terminal's size.
        let (mut rows, mut cols) = (rows, cols);
        let mut line = Vec::new();
        let limit = command
            .timeout
            .unwrap_or(std::time::Duration::from_secs(10));
        let started = std::time::Instant::now();
        while !line.contains(&b'\n') {
            let left = limit.saturating_sub(started.elapsed());
            match events.recv_timeout(left) {
                Ok(TerminalEvent::Input(data)) => line.extend(data),
                Ok(TerminalEvent::Resize { rows: r, cols: c }) => (rows, cols) = (r, c),
                Err(_) => {
                    return Ok(GuestOutcome {
                        exit: GuestExit::TimedOut,
                        stdout: vec![],
                        stderr: vec![],
                        truncated: false,
                    })
                }
            }
        }
        let text = String::from_utf8_lossy(&line);
        let out = format!("got:{}\n{rows} {cols}\n", text.trim_end()).into_bytes();
        if let Some(sink) = &command.output {
            sink.write(Stream::Stdout, &out);
        }
        Ok(GuestOutcome {
            exit: GuestExit::Code(0),
            stdout: out,
            stderr: vec![],
            truncated: false,
        })
    }

    fn keep(&mut self, command: &GuestCommand) -> Result<KeepOutcome, Error> {
        if self.machine.no_clones {
            return Err(Error::TierUnsupported {
                tier: FAKE_TIER,
                feature: TierFeature::Clones,
            });
        }
        if arg(command, 0) != "wait-input" {
            return self.exec(command).map(KeepOutcome::Ended);
        }
        Ok(KeepOutcome::Kept(CloneSource {
            digest: "c".repeat(64),
            memory: 1 << 20,
            output: b"ready\n".to_vec(),
            command: vec![],
            state: std::env::temp_dir().join("fake.state"),
            image: std::env::temp_dir().join("fake.img"),
        }))
    }

    fn keep_writable(&mut self, command: &GuestCommand) -> Result<KeepOutcome, Error> {
        let mut outcome = self.keep(command)?;
        if let KeepOutcome::Kept(source) = &mut outcome {
            source.state.set_file_name("writable.state");
            source.digest = "d".repeat(64);
        }
        Ok(outcome)
    }

    fn start_clone(
        &mut self,
        source: &CloneSource,
        command: &CloneCommand,
    ) -> Result<Box<dyn CloneRun>, Error> {
        if self.machine.no_clones {
            return Err(Error::TierUnsupported {
                tier: FAKE_TIER,
                feature: TierFeature::Clones,
            });
        }
        self.machine.clones.fetch_add(1, Ordering::SeqCst);
        self.machine
            .priorities
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(command.priority);
        Ok(Box::new(FakeClone {
            writable: source.state.ends_with("writable.state"),
            input: command.input.clone(),
            usage: self.machine.usage,
            interrupted: command.interrupted.clone(),
            clones: self.machine.clones.clone(),
        }))
    }

    fn stop(self: Box<Self>) -> Result<Usage, Error> {
        Ok(self.machine.usage)
    }
}

/// A clone of a fake guest's kept `wait-input`.
struct FakeClone {
    writable: bool,
    input: Vec<u8>,
    usage: Usage,
    interrupted: Option<Arc<AtomicBool>>,
    clones: Arc<AtomicUsize>,
}

impl CloneRun for FakeClone {
    fn wait_with_changes(
        self: Box<Self>,
    ) -> Result<(GuestOutcome, Usage, ampoule_sandbox::Changeset), Error> {
        let mut changes = ampoule_sandbox::Changeset::default();
        if self.writable {
            changes.added.push(ampoule_sandbox::Change::file(
                String::from_utf8_lossy(&self.input).into_owned(),
            ));
        }
        let (outcome, usage) = self.wait()?;
        Ok((outcome, usage, changes))
    }

    fn wait(self: Box<Self>) -> Result<(GuestOutcome, Usage), Error> {
        self.clones.fetch_sub(1, Ordering::SeqCst);
        let text = String::from_utf8_lossy(&self.input).into_owned();
        if text == "lose" {
            return Err(Error::GuestLost(io::Error::other("the clone ended")));
        }
        let stopped = self
            .interrupted
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst));
        let exit = match text.strip_prefix("exit ") {
            _ if stopped => GuestExit::Interrupted,
            Some(code) => GuestExit::Code(code.trim().parse().unwrap_or(1)),
            None => GuestExit::Code(0),
        };
        let outcome = GuestOutcome {
            exit,
            stdout: format!("got:{text}").into_bytes(),
            stderr: vec![],
            truncated: false,
        };
        Ok((outcome, self.usage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine_contract::{command, Subject};

    /// The fake, described for the contract.
    struct FakeSubject;

    impl Subject for FakeSubject {
        fn machine(&self) -> Box<dyn Machine> {
            Box::new(FakeMachine::default())
        }
        fn expected_build(&self) -> String {
            FAKE_BUILD.to_string()
        }
        fn world(&self, grants: Vec<Grant>) -> World {
            World {
                image: std::env::temp_dir(),
                root_image: None,
                image_digest: "0000000000000000000000000000000000000000000000000000000000000000"
                    .into(),
                grants,
                memory_mib: 512,
                cpus: 1,
                relay: None,
                trust: None,
                ports: vec![],
                proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
                overlay: None,
                disks: vec![],
            }
        }
        fn exits(&self, code: i32, stdout: &str, stderr: &str) -> GuestCommand {
            command(&["exit", &code.to_string(), stdout, stderr])
        }
        fn missing(&self) -> GuestCommand {
            command(&["missing"])
        }
        fn writes(&self, path: &str, text: &str) -> GuestCommand {
            command(&["write", path, text])
        }
        fn reads(&self, path: &str) -> GuestCommand {
            command(&["cat", path])
        }
        fn floods(&self, bytes: usize) -> GuestCommand {
            command(&["flood", &bytes.to_string()])
        }
        fn hangs(&self) -> GuestCommand {
            command(&["hang"])
        }
        fn writes_late(&self, path: &str, delay_ms: u64) -> GuestCommand {
            command(&["late", path, &delay_ms.to_string()])
        }
        fn speaks_then_hangs(&self) -> GuestCommand {
            command(&["speak"])
        }
        fn terminal_echo(&self) -> GuestCommand {
            command(&["terminal-echo"])
        }
    }

    crate::machine_contract!(FakeSubject);

    fn world() -> World {
        FakeSubject.world(vec![])
    }

    #[test]
    fn it_fails_on_demand_and_the_start_checks_catch_each_failure() {
        use ampoule_sandbox::{boot_checked, ErrorCode};
        let code = |machine: FakeMachine| {
            boot_checked(&machine, &world(), FAKE_BUILD)
                .err()
                .map(|e| e.code())
        };
        assert_eq!(code(FakeMachine::default()), None);
        let networked = FakeMachine {
            interface: Some("eth0".into()),
            ..Default::default()
        };
        assert_eq!(code(networked), Some(ErrorCode::StartCheckFailed));
        let mounted = FakeMachine {
            extra_mount: Some("/home".into()),
            ..Default::default()
        };
        assert_eq!(code(mounted), Some(ErrorCode::StartCheckFailed));
        let other = FakeMachine {
            build: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(code(other), Some(ErrorCode::StartCheckFailed));
        let broken = FakeMachine {
            cannot_boot: true,
            ..Default::default()
        };
        assert_eq!(code(broken), Some(ErrorCode::SandboxUnavailable));
    }

    #[test]
    fn a_lost_guest_is_reported_as_lost() {
        let machine = FakeMachine {
            loses_guest: true,
            ..Default::default()
        };
        let mut guest = machine.boot(&world()).unwrap();
        let error = guest.exec(&command(&["exit", "0"])).unwrap_err();
        assert_eq!(error.code(), ampoule_sandbox::ErrorCode::GuestLost);
    }
}

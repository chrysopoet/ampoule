//! The contract of the [`Machine`] and [`Guest`] ports: the cases every adapter passes. An adapter
//! describes how to make a machine, a world and each kind of command with a [`Subject`], and
//! [`crate::machine_contract!`] turns every case into a test.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use sequester::NotStarted;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ampoule_sandbox::{
    boot_checked, Access, Grant, GuestCommand, GuestExit, Machine, OutputSink, Stream, World,
    OUTPUT_LIMIT,
};
use tempfile::TempDir;

/// How to make, for one adapter, the machine and the commands the cases need. A command is given as
/// the program and its arguments; the adapter's guest has to run them.
pub trait Subject {
    /// The machine under test.
    fn machine(&self) -> Box<dyn Machine>;
    /// The build the agent reports, which the start checks expect.
    fn expected_build(&self) -> String;
    /// A world with these grants.
    fn world(&self, grants: Vec<Grant>) -> World;
    /// A command that writes `stdout` and `stderr` (plain words) and exits with `code`.
    fn exits(&self, code: i32, stdout: &str, stderr: &str) -> GuestCommand;
    /// A command that does not exist.
    fn missing(&self) -> GuestCommand;
    /// A command that writes `text` to the file `path` of the guest, and exits 0 if it could.
    fn writes(&self, path: &str, text: &str) -> GuestCommand;
    /// A command that writes the content of the file `path` of the guest, and exits 0 if it could.
    fn reads(&self, path: &str) -> GuestCommand;
    /// A command that writes `bytes` bytes of `x` to standard output and exits 0.
    fn floods(&self, bytes: usize) -> GuestCommand;
    /// A command that runs for a long time (half a minute at least), until it is stopped.
    fn hangs(&self) -> GuestCommand;
    /// A command that waits `delay_ms` milliseconds, then writes `late` to the file `path` of the
    /// guest.
    fn writes_late(&self, path: &str, delay_ms: u64) -> GuestCommand;
    /// A command that writes `first` and a newline to standard output, then runs like
    /// [`Subject::hangs`].
    fn speaks_then_hangs(&self) -> GuestCommand;
    /// A command, for a terminal, that reads a line and writes `got:LINE`, then the terminal's rows
    /// and columns as `stty size` gives them.
    fn terminal_echo(&self) -> GuestCommand;
}

/// A command from words, for adapters whose guest runs real programs.
pub fn command(words: &[&str]) -> GuestCommand {
    GuestCommand::new(words.iter().map(OsString::from))
}

/// One case of the contract, run for a subject.
pub type Case = fn(&dyn Subject);

/// Every case of the contract, by name, in the order [`crate::machine_contract!`] writes them: the
/// one table of the cases. [`run_all_except`] runs it.
pub const CASES: &[(&str, Case)] = &[
    (
        "a_booted_guest_passes_the_start_checks",
        a_booted_guest_passes_the_start_checks,
    ),
    (
        "a_command_reports_its_exit_code_and_its_output",
        a_command_reports_its_exit_code_and_its_output,
    ),
    (
        "a_command_that_does_not_exist_is_not_started",
        a_command_that_does_not_exist_is_not_started,
    ),
    (
        "commands_run_one_after_another_in_one_guest",
        commands_run_one_after_another_in_one_guest,
    ),
    (
        "a_read_write_grant_is_written_on_the_host",
        a_read_write_grant_is_written_on_the_host,
    ),
    (
        "a_read_only_grant_cannot_be_written",
        a_read_only_grant_cannot_be_written,
    ),
    (
        "a_file_of_the_host_is_read_in_the_guest",
        a_file_of_the_host_is_read_in_the_guest,
    ),
    (
        "output_over_the_limit_is_cut_and_says_so",
        output_over_the_limit_is_cut_and_says_so,
    ),
    (
        "a_guest_that_expects_another_build_is_refused",
        a_guest_that_expects_another_build_is_refused,
    ),
    (
        "a_command_past_its_time_limit_is_stopped_and_says_so",
        a_command_past_its_time_limit_is_stopped_and_says_so,
    ),
    (
        "an_interrupted_command_is_stopped_and_says_so",
        an_interrupted_command_is_stopped_and_says_so,
    ),
    (
        "the_sink_gets_the_output_the_outcome_holds",
        the_sink_gets_the_output_the_outcome_holds,
    ),
    (
        "output_reaches_the_sink_before_the_command_ends",
        output_reaches_the_sink_before_the_command_ends,
    ),
    (
        "a_command_stopped_at_its_limit_does_not_go_on_running",
        a_command_stopped_at_its_limit_does_not_go_on_running,
    ),
    (
        "a_command_on_a_terminal_gets_its_input_and_its_size",
        a_command_on_a_terminal_gets_its_input_and_its_size,
    ),
];

/// Runs every case of [`CASES`] for `subject` except those `except` names, one after another, and
/// gives the names it ran. For an adapter that cannot give every case: its decision names each
/// case it leaves out and why, and a case added to the contract later runs for it too. A name in
/// `except` that is no case panics, so a renamed case is not left out silently.
pub fn run_all_except(subject: &dyn Subject, except: &[&str]) -> Vec<&'static str> {
    for name in except {
        assert!(
            CASES.iter().any(|(case, _)| case == name),
            "{name} is not a case of the machine contract"
        );
    }
    let mut ran = vec![];
    for (name, case) in CASES {
        if except.contains(name) {
            continue;
        }
        eprintln!("machine contract: {name}");
        case(subject);
        ran.push(*name);
    }
    ran
}

/// Writes one `#[test]` for each case of the contract, in a module `machine_contract`, for the
/// subject that the expression makes. The expression is evaluated in the calling module. The
/// module also checks that its cases are the [`CASES`] table's.
#[macro_export]
macro_rules! machine_contract {
    ($subject:expr $(, #[$meta:meta])*) => {
        mod machine_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::machine_contract::Subject {
                $subject
            }

            $crate::machine_contract!(@cases ($(#[$meta])*)
                a_booted_guest_passes_the_start_checks
                a_command_reports_its_exit_code_and_its_output
                a_command_that_does_not_exist_is_not_started
                commands_run_one_after_another_in_one_guest
                a_read_write_grant_is_written_on_the_host
                a_read_only_grant_cannot_be_written
                a_file_of_the_host_is_read_in_the_guest
                output_over_the_limit_is_cut_and_says_so
                a_guest_that_expects_another_build_is_refused
                a_command_past_its_time_limit_is_stopped_and_says_so
                an_interrupted_command_is_stopped_and_says_so
                the_sink_gets_the_output_the_outcome_holds
                output_reaches_the_sink_before_the_command_ends
                a_command_stopped_at_its_limit_does_not_go_on_running
                a_command_on_a_terminal_gets_its_input_and_its_size
            );

            #[test]
            fn the_cases_are_the_tables() {
                let written = [
                    "a_booted_guest_passes_the_start_checks",
                    "a_command_reports_its_exit_code_and_its_output",
                    "a_command_that_does_not_exist_is_not_started",
                    "commands_run_one_after_another_in_one_guest",
                    "a_read_write_grant_is_written_on_the_host",
                    "a_read_only_grant_cannot_be_written",
                    "a_file_of_the_host_is_read_in_the_guest",
                    "output_over_the_limit_is_cut_and_says_so",
                    "a_guest_that_expects_another_build_is_refused",
                    "a_command_past_its_time_limit_is_stopped_and_says_so",
                    "an_interrupted_command_is_stopped_and_says_so",
                    "the_sink_gets_the_output_the_outcome_holds",
                    "output_reaches_the_sink_before_the_command_ends",
                    "a_command_stopped_at_its_limit_does_not_go_on_running",
                    "a_command_on_a_terminal_gets_its_input_and_its_size",
                ];
                let table: Vec<&str> = $crate::machine_contract::CASES
                    .iter()
                    .map(|(name, _)| *name)
                    .collect();
                assert_eq!(table, written);
            }
        }
    };
    (@cases ($($attrs:tt)*)) => {};
    (@cases ($($attrs:tt)*) $first:ident $($rest:ident)*) => {
        $($attrs)*
        #[test]
        fn $first() {
            $crate::machine_contract::$first(&subject());
        }
        $crate::machine_contract!(@cases ($($attrs)*) $($rest)*);
    };
}

/// The commands of the contract for a guest whose root has a POSIX shell at `sh` and the usual
/// tools (`printf`, `cat`, `head`, `tr`, `sleep`, `stty`), as busybox gives them: a [`Subject`]
/// of a real guest takes them from here, so every tier runs the same programs.
pub mod shell {
    use ampoule_sandbox::GuestCommand;

    use super::command;

    /// `sh -c SCRIPT sh ARGS...`: a script with its arguments as `$1` and on.
    pub fn sh(script: &str, args: &[&str]) -> GuestCommand {
        let mut words = vec!["sh", "-c", script, "sh"];
        words.extend_from_slice(args);
        command(&words)
    }

    /// See [`super::Subject::exits`].
    pub fn exits(code: i32, stdout: &str, stderr: &str) -> GuestCommand {
        sh(
            r#"printf %s "$1"; printf %s "$2" >&2; exit "$3""#,
            &[stdout, stderr, &code.to_string()],
        )
    }
    /// See [`super::Subject::missing`].
    pub fn missing() -> GuestCommand {
        command(&["/nonexistent/program"])
    }
    /// See [`super::Subject::writes`].
    pub fn writes(path: &str, text: &str) -> GuestCommand {
        sh(r#"printf %s "$1" > "$2""#, &[text, path])
    }
    /// See [`super::Subject::reads`].
    pub fn reads(path: &str) -> GuestCommand {
        command(&["cat", path])
    }
    /// See [`super::Subject::hangs`].
    pub fn hangs() -> GuestCommand {
        sh("sleep 30", &[])
    }
    /// See [`super::Subject::writes_late`].
    pub fn writes_late(path: &str, delay_ms: u64) -> GuestCommand {
        let seconds = format!("{}.{:03}", delay_ms / 1000, delay_ms % 1000);
        sh("sleep \"$1\"; echo late > \"$2\"", &[&seconds, path])
    }
    /// See [`super::Subject::speaks_then_hangs`].
    pub fn speaks_then_hangs() -> GuestCommand {
        sh("echo first; sleep 30", &[])
    }
    /// See [`super::Subject::terminal_echo`].
    pub fn terminal_echo() -> GuestCommand {
        sh("read line; echo got:$line; stty size", &[])
    }
    /// See [`super::Subject::floods`].
    pub fn floods(bytes: usize) -> GuestCommand {
        sh(
            r#"head -c "$1" /dev/zero | tr '\0' x"#,
            &[&bytes.to_string()],
        )
    }
}

struct Folders {
    _dir: TempDir,
    rw: std::path::PathBuf,
    ro: std::path::PathBuf,
}

fn folders() -> (Folders, Vec<Grant>) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let (rw, ro) = (dir.path().join("rw"), dir.path().join("ro"));
    fs::create_dir(&rw).unwrap();
    fs::create_dir(&ro).unwrap();
    // The folders are given by their real paths, as an adapter that resolves links would see them.
    let (rw, ro) = (
        fs::canonicalize(&rw).unwrap(),
        fs::canonicalize(&ro).unwrap(),
    );
    let grants = vec![
        Grant {
            host: rw.clone(),
            guest: "/work".to_string(),
            access: Access::ReadWrite,
        },
        Grant {
            host: ro.clone(),
            guest: "/vendor".to_string(),
            access: Access::ReadOnly,
        },
    ];
    (Folders { _dir: dir, rw, ro }, grants)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A guest that has exactly the grants and the expected build passes the start checks.
pub fn a_booted_guest_passes_the_start_checks(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (guest, _) = boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    guest.stop().unwrap();
}

/// A command's exit code and both streams come back.
pub fn a_command_reports_its_exit_code_and_its_output(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let outcome = guest.exec(&subject.exits(3, "out", "err")).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(3));
    assert_eq!(
        (text(&outcome.stdout).trim(), text(&outcome.stderr).trim()),
        ("out", "err")
    );
    assert!(!outcome.truncated);
    guest.stop().unwrap();
}

/// A command that does not exist is reported as not started, not as an error of the guest.
pub fn a_command_that_does_not_exist_is_not_started(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let outcome = guest.exec(&subject.missing()).unwrap();
    assert_eq!(outcome.exit, GuestExit::NotStarted(NotStarted::NotFound));
    // The guest is still usable.
    assert_eq!(
        guest.exec(&subject.exits(0, "", "")).unwrap().exit,
        GuestExit::Code(0)
    );
    guest.stop().unwrap();
}

/// One guest runs several commands, each with its own result.
pub fn commands_run_one_after_another_in_one_guest(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    for code in [0, 1, 2] {
        let outcome = guest.exec(&subject.exits(code, "n", "")).unwrap();
        assert_eq!(outcome.exit, GuestExit::Code(code));
    }
    guest.stop().unwrap();
}

/// What a guest writes to a read-write grant is on the host.
pub fn a_read_write_grant_is_written_on_the_host(subject: &dyn Subject) {
    let (folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let outcome = guest
        .exec(&subject.writes("/work/made.txt", "from the guest"))
        .unwrap();
    assert_eq!(
        outcome.exit,
        GuestExit::Code(0),
        "{}",
        text(&outcome.stderr)
    );
    guest.stop().unwrap();
    assert_eq!(
        fs::read_to_string(folders.rw.join("made.txt")).unwrap(),
        "from the guest"
    );
}

/// A guest cannot write to a read-only grant: the command fails and the host is unchanged.
pub fn a_read_only_grant_cannot_be_written(subject: &dyn Subject) {
    let (folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let outcome = guest
        .exec(&subject.writes("/vendor/made.txt", "no"))
        .unwrap();
    assert_ne!(outcome.exit, GuestExit::Code(0));
    guest.stop().unwrap();
    assert!(!Path::new(&folders.ro.join("made.txt")).exists());
}

/// A file on the host, in a grant, is read in the guest.
pub fn a_file_of_the_host_is_read_in_the_guest(subject: &dyn Subject) {
    let (folders, grants) = folders();
    fs::write(folders.ro.join("given.txt"), "from the host").unwrap();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let outcome = guest.exec(&subject.reads("/vendor/given.txt")).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    assert_eq!(text(&outcome.stdout), "from the host");
    guest.stop().unwrap();
}

/// Output over the limit is cut at the limit, and the outcome says so.
pub fn output_over_the_limit_is_cut_and_says_so(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let outcome = guest.exec(&subject.floods(OUTPUT_LIMIT + 1024)).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    assert_eq!(outcome.stdout.len(), OUTPUT_LIMIT);
    assert!(outcome.truncated);
    guest.stop().unwrap();
}

/// A guest whose agent is not the expected build is refused, and the error says it is a start check.
pub fn a_guest_that_expects_another_build_is_refused(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    match boot_checked(&*subject.machine(), &world, "another build") {
        Err(error) => assert_eq!(error.code(), ampoule_sandbox::ErrorCode::StartCheckFailed),
        Ok(_) => panic!("a guest of another build was accepted"),
    }
}

/// A command that runs past its time limit is stopped at the limit, and the outcome says so.
pub fn a_command_past_its_time_limit_is_stopped_and_says_so(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let mut command = subject.hangs();
    command.timeout = Some(std::time::Duration::from_millis(300));
    let started = std::time::Instant::now();
    let outcome = guest.exec(&command).unwrap();
    assert_eq!(outcome.exit, GuestExit::TimedOut);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the limit was not enforced"
    );
    guest.stop().unwrap();
}

/// A command whose caller is interrupted is stopped, and the outcome says so.
pub fn an_interrupted_command_is_stopped_and_says_so(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let mut command = subject.hangs();
    command.interrupted = Some(flag.clone());
    let setter = flag.clone();
    let interrupt = thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(300));
        setter.store(true, Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    let outcome = guest.exec(&command).unwrap();
    interrupt.join().unwrap();
    assert_eq!(outcome.exit, GuestExit::Interrupted);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the interruption was not seen"
    );
    guest.stop().unwrap();
}

/// What a sink received: each piece with its stream and when it came.
type Received = Arc<Mutex<Vec<(Stream, Vec<u8>, Instant)>>>;

fn recording_sink() -> (OutputSink, Received) {
    let received: Received = Arc::default();
    let into = received.clone();
    let sink = OutputSink::new(move |stream, data| {
        into.lock()
            .unwrap()
            .push((stream, data.to_vec(), Instant::now()));
    });
    (sink, received)
}

fn joined(received: &Received, stream: Stream) -> Vec<u8> {
    received
        .lock()
        .unwrap()
        .iter()
        .filter(|(s, _, _)| *s == stream)
        .flat_map(|(_, data, _)| data.clone())
        .collect()
}

/// A command's output sink receives, stream by stream and in order, what the outcome holds.
pub fn the_sink_gets_the_output_the_outcome_holds(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let (sink, received) = recording_sink();
    let mut command = subject.exits(3, "out", "err");
    command.output = Some(sink);
    let outcome = guest.exec(&command).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(3));
    assert_eq!(joined(&received, Stream::Stdout), outcome.stdout);
    assert_eq!(joined(&received, Stream::Stderr), outcome.stderr);
    guest.stop().unwrap();
}

/// Output reaches the sink while the command still runs, not when it ends.
pub fn output_reaches_the_sink_before_the_command_ends(subject: &dyn Subject) {
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let (sink, received) = recording_sink();
    let mut command = subject.speaks_then_hangs();
    command.output = Some(sink);
    command.timeout = Some(Duration::from_secs(2));
    let outcome = guest.exec(&command).unwrap();
    let ended = Instant::now();
    assert_eq!(outcome.exit, GuestExit::TimedOut);
    let first = received
        .lock()
        .unwrap()
        .first()
        .map(|(_, data, at)| (data.clone(), *at));
    let (data, at) = first.expect("no output reached the sink");
    assert!(data.starts_with(b"first"), "{}", text(&data));
    assert!(
        ended.duration_since(at) >= Duration::from_secs(1),
        "the output came only at the end"
    );
    guest.stop().unwrap();
}

/// A command stopped at its time limit is stopped in the guest too: what it would have done after
/// does not happen, while the guest goes on.
pub fn a_command_stopped_at_its_limit_does_not_go_on_running(subject: &dyn Subject) {
    let (folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let mut command = subject.writes_late("/work/late.txt", 1000);
    command.timeout = Some(Duration::from_millis(300));
    assert_eq!(guest.exec(&command).unwrap().exit, GuestExit::TimedOut);
    thread::sleep(Duration::from_millis(1500));
    // The guest is still usable, and the stopped command wrote nothing.
    assert_eq!(
        guest.exec(&subject.exits(0, "", "")).unwrap().exit,
        GuestExit::Code(0)
    );
    guest.stop().unwrap();
    assert!(
        !folders.rw.join("late.txt").exists(),
        "the command went on after its limit"
    );
}

/// A command on a terminal gets what is typed, and the size it is given and then changed to; what it
/// writes reaches the sink.
pub fn a_command_on_a_terminal_gets_its_input_and_its_size(subject: &dyn Subject) {
    use ampoule_sandbox::TerminalEvent;
    let (_folders, grants) = folders();
    let world = subject.world(grants);
    let (mut guest, _) =
        boot_checked(&*subject.machine(), &world, &subject.expected_build()).unwrap();
    let (sink, received) = recording_sink();
    let mut command = subject.terminal_echo();
    command.output = Some(sink);
    command.timeout = Some(Duration::from_secs(20));
    let (events, receiver) = std::sync::mpsc::channel();
    events
        .send(TerminalEvent::Resize {
            rows: 40,
            cols: 100,
        })
        .unwrap();
    events.send(TerminalEvent::Input(b"hi\n".to_vec())).unwrap();
    let outcome = guest.terminal(&command, 24, 80, receiver).unwrap();
    assert_eq!(
        outcome.exit,
        GuestExit::Code(0),
        "{}",
        text(&outcome.stdout)
    );
    let shown = text(&joined(&received, Stream::Stdout));
    assert!(shown.contains("got:hi"), "{shown}");
    assert!(shown.contains("40 100"), "{shown}");
    drop(events);
    guest.stop().unwrap();
}

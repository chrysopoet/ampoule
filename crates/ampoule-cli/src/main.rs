//! The `ampoule` command: runs a program under supervision and reports how it ended. It parses
//! arguments, calls the `ampoule` libraries and prints the answer, following the command-line rules
//! of the principles: `--json` for scripts, errors with stable codes, and the exit codes they name.

mod error;
#[cfg(unix)]
mod kept;
mod native;
mod output;
mod receipt;
mod schema;
mod session;
#[cfg(unix)]
mod toolchain;
#[cfg(unix)]
mod vm;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ampoule::{Program, Start, Stdout};
use ampoule_process::System;
use clap::{Parser, Subcommand};

use error::CliError;

/// The exit code when standard output is closed before everything was written.
const EXIT_OUTPUT_CLOSED: u8 = 141;

/// The root help ends with this: what the product is for, and how to start. A test checks that each
/// command in it parses, so it cannot go stale unseen.
const START_HERE: &str =
    "Start here: ampoule runs a program, stops it and everything it started at a time limit, and
reports how it ended, how long it took and its peak memory.

  ampoule run -- make test                       run a program, and report on standard error
  ampoule run --timeout 10m -- make test         stop it after ten minutes
  ampoule run --json -- make test                the report as JSON on standard output

It also confines a program, in one of two sandboxes:

  ampoule vm run --workspace . -- sh -c ls
      the VM sandbox: a Linux microVM over a copy of the project: the strongest isolation, the
      changes as a diff, the network only to named hosts; no GPU. With no policy on a terminal,
      the default: the workspace alone, no host, the base image
  ampoule native run --folder tools --gpu -- convert
      the native sandbox: the system's own sandbox: the machine's own programs and the GPU, files
      read in place, no network out

`ampoule schema` prints the JSON of every --json output, and every error code.";

#[derive(Parser)]
#[command(
    name = "ampoule",
    version,
    about = "Runs a program under supervision: a time limit, a stop of everything it started, and its peak memory",
    after_help = START_HERE
)]
struct Cli {
    /// Print the result, or the error, as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a program, with no shell, and report its exit code, the time it took and its peak
    /// memory. Everything it starts is stopped when it ends. Without --json, the program's output
    /// goes to ours and the report to standard error; with --json, the program's standard output
    /// goes to our standard error, and the report is the only thing on standard output. A program
    /// that ran is a success (exit 0) whatever its own exit code, which the report gives.
    Run {
        /// Stop the program, and everything it started, after this long: a number with ms, s, m or
        /// h, such as 500ms or 10m. Without it, there is no limit.
        #[arg(long, value_parser = parse_duration)]
        timeout: Option<Duration>,
        /// The program, then its arguments, after --.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// The VM sandbox: a Linux microVM over a copy of the project: the strongest isolation, the
    /// changes as a diff, the network only to named hosts; no GPU. A run has only what its policy
    /// file grants: its folders, its hosts and its secrets. The copy's changes are discarded unless
    /// --apply is given, and the report says what the run did. The policy is TOML; `ampoule schema`
    /// describes it. Unix only for now.
    Vm {
        #[command(subcommand)]
        command: VmCommand,
    },
    /// The native sandbox: the system's own sandbox (the App Sandbox on macOS, Landlock on Linux):
    /// the machine's own programs and the GPU, files read in place, no network out. A program reads
    /// only its own folder, the files given with --file and the folders given with --read-only,
    /// writes only a folder of its own, may listen with --listen, and is granted the GPU with --gpu.
    Native {
        #[command(subcommand)]
        command: NativeCommand,
    },
    /// Verify the signed receipt of a run in the VM sandbox, or show this user's receipt key.
    Receipt {
        #[command(subcommand)]
        command: ReceiptCommand,
    },
    /// Kept copies of the VM sandbox (ADR 0053): a copy kept after a sandbox session with `vm
    /// session --keep`, whose changes are listed, applied and reverted, as often as wanted, and which
    /// a later session opens with --kept. A fork is a copy of a copy, for agents that share work.
    Kept {
        #[command(subcommand)]
        command: KeptCommand,
    },
    /// The workspace's policy (ADR 0055): the file the VM sandbox reads when no --policy is given.
    Policy {
        #[command(subcommand)]
        command: PolicyCommand,
    },
    /// Toolchain packs: pin, on this machine, the versions a policy names.
    Toolchain {
        #[command(subcommand)]
        command: ToolchainCommand,
    },
    /// Print the JSON Schema of every --json output, with every error code. Always JSON, so a script
    /// or a model can read the interface from the program itself.
    Schema,
}

#[derive(Subcommand)]
enum KeptCommand {
    /// List the kept copies: each id, its source, its parent if it is a fork, and how many changes
    /// it holds.
    List,
    /// Show a kept copy's changes: + added, ~ changed, - deleted, a directory with a /.
    Show {
        /// The kept copy's id.
        id: String,
    },
    /// Write a kept copy's changes to its source: the project, or for a fork its parent copy. With
    /// PATHs, only the changes at or below them; without, all of them, after a confirmation (or
    /// --yes). Refused, writing nothing, when a path changed in the copy since it was listed
    /// (change_moved) or in the source meanwhile (workspace_changed).
    Apply {
        /// The kept copy's id.
        id: String,
        /// Paths of the copy, relative to it.
        paths: Vec<PathBuf>,
        /// Apply every change without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Put the source's present version back in the copy for its changes at or below each PATH;
    /// without PATHs, for all of them, after a confirmation (or --yes).
    Revert {
        /// The kept copy's id.
        id: String,
        /// Paths of the copy, relative to it.
        paths: Vec<PathBuf>,
        /// Revert every change without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Make a fork of a kept copy: a new kept copy whose source is that copy, for an agent of its
    /// own. Prints the fork's id.
    Fork {
        /// The kept copy's id.
        id: String,
    },
    /// Remove a kept copy, after the user types its id (or --yes). Refused while a sandbox session
    /// runs on it or it has forks (kept_copy_busy).
    Discard {
        /// The kept copy's id.
        id: String,
        /// Remove it without asking.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum PolicyCommand {
    /// Write the default policy as the workspace's policy, with a comment on each field, for you to
    /// edit. The project's toolchains, found from Cargo.toml, rust-toolchain.toml, package.json and
    /// go.mod, are named and locked. Refused when the workspace has one (policy_exists). On a
    /// terminal, a folder with no workspace is asked about; with no terminal, --init makes it.
    Init {
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Make the workspace of DIR, as workroom proposes it, when it has none.
        #[arg(long)]
        init: bool,
    },
    /// Print where the workspace's policy is, and whether it is there.
    Path {
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ToolchainCommand {
    /// Resolve each pack on this machine, from its vendor's published checksums: download it, check
    /// it, assemble it and take the digest of its tree, then pin its rows in the lock beside the
    /// policy file (its path with the extension `lock`). A run reads only the policy's exact
    /// versions and the lock, and downloads nothing for them. A pack that the shipped catalog has
    /// is reviewed already and is not locked. The answer's schema is `toolchain_lock` in `ampoule
    /// schema`.
    Lock {
        /// The policy file whose lock is written. Without it, the policy of the workspace of the
        /// current folder (ADR 0055), as `ampoule policy path` shows it.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// The packs to lock, each TOOL@VERSION with an exact version, such as go@1.27.5. The
        /// tools it can resolve are node, go and rust.
        #[arg(required = true, value_name = "TOOL@VERSION")]
        refs: Vec<String>,
    },
}

#[derive(Subcommand)]
enum ReceiptCommand {
    /// Check the signature of a run's receipt: the JSON document `vm run --json` printed, read
    /// from --file or standard input (its schema is the `vm_run` output in `ampoule schema`).
    /// A receipt that does not verify exits 3, with the code receipt_invalid.
    Verify {
        /// The run's JSON document. Without it, standard input.
        #[arg(long, value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Print this user's public receipt key, made the first time it is needed.
    Key,
}

#[derive(Subcommand)]
enum NativeCommand {
    /// Run PROGRAM, a path inside the folder DIR, in the native sandbox, in the foreground, until it
    /// exits or Ctrl-C. `{files}` in an argument is the folder where the --file files are. The
    /// report gives how it ended, the tail of its standard error, its group's peak memory, and
    /// whether the GPU was granted and whether the system could withhold it.
    Run {
        /// The program's folder: its programs and libraries.
        #[arg(long, value_name = "DIR")]
        folder: PathBuf,
        /// A file or folder the program reads, such as a model, as NAME=PATH. It is put in the
        /// files folder under NAME. Repeat for several.
        #[arg(long = "file", value_name = "NAME=PATH")]
        files: Vec<String>,
        /// An absolute folder the program may read where it is, such as an interpreter's install.
        /// Repeat for several.
        #[arg(long, value_name = "DIR")]
        read_only: Vec<PathBuf>,
        /// Let the program listen on a TCP port of the loopback.
        #[arg(long)]
        listen: bool,
        /// Let the program serve on a Unix socket named NAME, in an owner-only folder, which it binds
        /// at the path `{socket}` stands for in its arguments. The path to connect to is printed on
        /// standard error as the program starts. Without --listen, the program has no TCP at all.
        #[arg(long, value_name = "NAME")]
        socket: Option<String>,
        /// Let the program use the GPU. Off by default. Linux withholds the GPU without it; macOS
        /// cannot, and the report says so.
        #[arg(long)]
        gpu: bool,
        /// The program, a path inside DIR, then its arguments, after --.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
}

#[derive(Subcommand)]
enum VmCommand {
    /// Run a command in the VM sandbox over a copy of the project in DIR. DIR is in a workspace: on a
    /// terminal, one is asked about and made when it has none; with no terminal, --init makes it. The
    /// policy is read from --policy, or from standard input; on a terminal, with no --policy, the
    /// default policy is used.
    Run {
        /// The project folder: the run copies it, and changes it only with --apply.
        #[arg(long, value_name = "DIR")]
        workspace: PathBuf,
        /// Make the workspace of DIR, as workroom proposes it, when it has none. Needed when there is
        /// no terminal to ask on.
        #[arg(long)]
        init: bool,
        /// The policy file, in TOML. Without it, the policy is read from standard input; when
        /// standard input is a terminal, the default policy is used: the workspace alone, no host,
        /// the base image.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Stop the command, and everything in the guest, after this long: a number with ms, s, m or
        /// h. Without it, there is no limit.
        #[arg(long, value_parser = parse_duration)]
        timeout: Option<Duration>,
        /// Apply the copy's changes to the project after the run. Refused, changing nothing, if a
        /// file the run touched has changed meanwhile.
        #[arg(long)]
        apply: bool,
        /// The command, then its arguments, after --. It runs with no shell.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// Run a program on a terminal in the VM sandbox over a copy of the project in DIR, with this
    /// terminal attached: keys and the window's size go to the guest, what the program shows comes
    /// back (ADR 0033). For an interactive program, such as a shell or an agent. Needs a terminal;
    /// for a script, use vm session. The changes are discarded unless --apply, and standard error
    /// says what the run did when the program ends.
    Shell {
        /// The project folder: the shell works on a copy, and changes it only with --apply.
        #[arg(long, value_name = "DIR")]
        workspace: PathBuf,
        /// Make the workspace of DIR, as workroom proposes it, when it has none.
        #[arg(long)]
        init: bool,
        /// The policy file, in TOML. Without it, the default policy.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Apply the changes to the project when the program ends. Refused, changing nothing, if a
        /// file they touched has changed meanwhile.
        #[arg(long)]
        apply: bool,
        /// The program, then its arguments, after --. Without it, sh.
        #[arg(last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// Run many commands in one VM sandbox over one copy of the project in DIR, a sandbox session:
    /// each command sees what the ones before it wrote. Standard input has one command per line, as
    /// JSON ({"argv": ["make", "test"]}, with optional dir, env and timeout_ms); standard output has
    /// one JSON event per line: each command's output as it comes, its exit, and at the end of input
    /// the changes and the signed receipt of every command. Always JSON; `ampoule schema` describes
    /// the line (vm_session_command) and the events (vm_session_event).
    Session {
        /// The project folder: the sandbox session copies it, and changes it only with --apply.
        #[arg(long, value_name = "DIR")]
        workspace: PathBuf,
        /// Make the workspace of DIR, as workroom proposes it, when it has none.
        #[arg(long)]
        init: bool,
        /// The policy file, in TOML. Without it, the default policy: the workspace alone, no host,
        /// the base image. Standard input carries the commands.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Apply the changes of every command to the project at the end of input. Refused, changing
        /// nothing, if a file they touched has changed meanwhile.
        #[arg(long)]
        apply: bool,
        /// Keep the copy at the end of input instead of discarding it (ADR 0053); the finished
        /// event gives its id, for `ampoule kept` and a later --kept.
        #[arg(long)]
        keep: bool,
        /// Open the sandbox session on this kept copy instead of a new copy of DIR. DIR is the
        /// project the copy, or the copy it forks, was made from.
        #[arg(long, value_name = "ID")]
        kept: Option<String>,
        /// With --kept on a fork: before each command, take in what the parent copy changed; after
        /// it, publish its changes to the parent, whole or not at all. A path the parent changed
        /// that the fork changed too is a conflict, named in the exited event and never written
        /// over.
        #[arg(long, requires = "kept")]
        sync: bool,
    },
}

/// A duration as `--timeout` takes it: a whole number and a unit, `ms`, `s`, `m` or `h`.
fn parse_duration(text: &str) -> Result<Duration, String> {
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(|| format!("'{text}' has no unit; use ms, s, m or h"))?;
    let (number, unit) = text.split_at(split);
    let number: u64 = number
        .parse()
        .map_err(|_| format!("'{text}' does not start with a whole number"))?;
    let duration = match unit {
        "ms" => Duration::from_millis(number),
        "s" => Duration::from_secs(number),
        "m" => Duration::from_secs(number.saturating_mul(60)),
        "h" => Duration::from_secs(number.saturating_mul(3600)),
        _ => return Err(format!("'{unit}' is not a unit; use ms, s, m or h")),
    };
    if duration.is_zero() {
        return Err("a time limit must be more than zero".to_string());
    }
    Ok(duration)
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return parse_failure(error, wants_json(std::env::args_os())),
    };
    let as_json = cli.json;
    match run(cli.command, as_json) {
        Ok(answer) => {
            if let Some(report) = &answer.report {
                // Without --json the report is for people, beside the program's own output.
                let _ = io::stderr().write_all(report.as_bytes());
            }
            if answer.json.is_null() {
                // The command wrote its own output as it came (`vm session`).
                return ExitCode::SUCCESS;
            }
            write_out(&if as_json {
                output::json_text(&answer.json)
            } else {
                answer.text
            })
        }
        Err(error) => {
            report(&error, as_json);
            ExitCode::from(error.exit_code())
        }
    }
}

/// Writes the result. A closed output, as when piped into `head`, is exit code 141, not a crash.
fn write_out(text: &str) -> ExitCode {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
            ExitCode::from(EXIT_OUTPUT_CLOSED)
        }
        Err(error) => {
            let _ = writeln!(io::stderr(), "ampoule: could not write the result: {error}");
            ExitCode::from(1)
        }
    }
}

/// One line on standard error: `ampoule: <message>`, or a JSON object with the error's code.
fn report(error: &CliError, as_json: bool) {
    let line = if as_json {
        serde_json::json!({ "error": { "code": error.code(), "message": error.to_string() } })
            .to_string()
    } else {
        format!("ampoule: {error}")
    };
    let _ = writeln!(io::stderr(), "{line}");
}

/// Whether `--json` appears before `--` on the command line. Read from the arguments, not from
/// clap, so a usage error is reported as JSON even when clap cannot make sense of the rest.
fn wants_json(args: impl Iterator<Item = OsString>) -> bool {
    args.skip(1)
        .take_while(|arg| arg != "--")
        .any(|arg| arg == "--json")
}

/// Help and the version go to standard output with exit code 0. A usage error is reported like any
/// other error: one line, exit code 2.
fn parse_failure(error: clap::Error, as_json: bool) -> ExitCode {
    use clap::error::ErrorKind;
    match error.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => write_out(&error.to_string()),
        kind => {
            let rendered = error.to_string();
            let first = rendered
                .lines()
                .next()
                .unwrap_or("")
                .trim_start_matches("error:")
                .trim();
            let message = if kind == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                || first.is_empty()
            {
                "a command is needed; see --help".to_string()
            } else {
                format!("{first}; see --help")
            };
            report(&CliError::Usage(message), as_json);
            ExitCode::from(2)
        }
    }
}

/// A flag that Ctrl-C sets, so a wait ends and stops what it waits for.
fn interrupt_flag() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let set = flag.clone();
    if let Err(error) = ctrlc::set_handler(move || set.store(true, Ordering::SeqCst)) {
        let _ = writeln!(
            io::stderr(),
            "ampoule: warning: Ctrl-C cannot be handled ({error}); an interrupt may leave the program running"
        );
    }
    flag
}

fn run(command: Command, as_json: bool) -> Result<output::Answer, CliError> {
    match command {
        Command::Schema => {
            let document = schema::document();
            Ok(output::Answer {
                text: output::json_text(&document),
                report: None,
                json: document,
            })
        }
        Command::Vm {
            command:
                VmCommand::Run {
                    workspace,
                    init,
                    policy,
                    timeout,
                    apply,
                    argv,
                },
        } => {
            #[cfg(unix)]
            {
                vm::run(
                    vm::Args {
                        workspace,
                        init,
                        policy,
                        timeout,
                        apply,
                        argv,
                    },
                    interrupt_flag(),
                    as_json,
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (workspace, init, policy, timeout, apply, argv);
                Err(CliError::Sandbox(
                    ampoule_sandbox::Error::SandboxUnsupported {
                        reason: "the VM sandbox is Unix only so far (ADR 0005)",
                    },
                ))
            }
        }
        Command::Vm {
            command:
                VmCommand::Session {
                    workspace,
                    init,
                    policy,
                    apply,
                    keep,
                    kept,
                    sync,
                },
        } => {
            #[cfg(unix)]
            {
                vm::session(
                    vm::SessionArgs {
                        workspace,
                        init,
                        policy,
                        apply,
                        keep,
                        kept,
                        sync,
                    },
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (workspace, init, policy, apply, keep, kept, sync);
                Err(CliError::Sandbox(
                    ampoule_sandbox::Error::SandboxUnsupported {
                        reason: "the VM sandbox is Unix only so far (ADR 0005)",
                    },
                ))
            }
        }
        Command::Vm {
            command:
                VmCommand::Shell {
                    workspace,
                    init,
                    policy,
                    apply,
                    argv,
                },
        } => {
            #[cfg(unix)]
            {
                vm::shell(
                    vm::ShellArgs {
                        workspace,
                        init,
                        policy,
                        apply,
                        argv,
                    },
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (workspace, init, policy, apply, argv);
                Err(CliError::Sandbox(
                    ampoule_sandbox::Error::SandboxUnsupported {
                        reason: "the VM sandbox is Unix only so far (ADR 0005)",
                    },
                ))
            }
        }
        Command::Native {
            command:
                NativeCommand::Run {
                    folder,
                    files,
                    read_only,
                    listen,
                    socket,
                    gpu,
                    argv,
                },
        } => native::run(
            native::Args {
                folder,
                files,
                read_only,
                listen,
                socket,
                gpu,
                argv,
            },
            interrupt_flag(),
        ),
        Command::Receipt {
            command: ReceiptCommand::Verify { file },
        } => receipt::verify(file),
        Command::Receipt {
            command: ReceiptCommand::Key,
        } => receipt::show_key(),
        Command::Kept { command } => {
            #[cfg(unix)]
            {
                kept::run(match command {
                    KeptCommand::List => kept::Action::List,
                    KeptCommand::Show { id } => kept::Action::Show { id },
                    KeptCommand::Apply { id, paths, yes } => kept::Action::Apply { id, paths, yes },
                    KeptCommand::Revert { id, paths, yes } => {
                        kept::Action::Revert { id, paths, yes }
                    }
                    KeptCommand::Fork { id } => kept::Action::Fork { id },
                    KeptCommand::Discard { id, yes } => kept::Action::Discard { id, yes },
                })
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(CliError::Sandbox(
                    ampoule_sandbox::Error::SandboxUnsupported {
                        reason: "the VM sandbox is Unix only so far (ADR 0005)",
                    },
                ))
            }
        }
        Command::Policy { command } => {
            #[cfg(unix)]
            {
                match command {
                    PolicyCommand::Init { workspace, init } => vm::policy_init(workspace, init),
                    PolicyCommand::Path { workspace } => vm::policy_path(workspace),
                }
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(CliError::Sandbox(
                    ampoule_sandbox::Error::SandboxUnsupported {
                        reason: "the VM sandbox is Unix only so far (ADR 0005)",
                    },
                ))
            }
        }
        Command::Toolchain {
            command: ToolchainCommand::Lock { policy, refs },
        } => {
            #[cfg(unix)]
            {
                toolchain::lock(toolchain::LockArgs { policy, refs })
            }
            #[cfg(not(unix))]
            {
                let _ = (policy, refs);
                Err(CliError::Sandbox(
                    ampoule_sandbox::Error::SandboxUnsupported {
                        reason: "the VM sandbox is Unix only so far (ADR 0005)",
                    },
                ))
            }
        }
        Command::Run { timeout, argv } => {
            // Without --json the program's output is ours, as it is written. With --json it is kept
            // and copied to standard error, so standard output carries only the report.
            let stdout = if as_json {
                Stdout::Keep
            } else {
                Stdout::Inherit
            };
            let start = Start::from_argv(&argv)?.stdout(stdout);
            let execution = System::new(interrupt_flag()).execute(&start, timeout)?;
            if as_json {
                let _ = io::stderr().write_all(&execution.stdout);
            }
            Ok(output::ran(&execution, timeout))
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// Every command the start-here text shows parses: its command names and its flags exist.
    #[test]
    fn the_start_here_text_shows_real_commands() {
        let commands: Vec<&str> = START_HERE
            .lines()
            .filter(|line| line.trim_start().starts_with("ampoule "))
            // A command ends where its explanation begins: after two spaces.
            .map(|line| line.trim_start().split("  ").next().unwrap())
            .collect();
        assert!(commands.len() >= 3, "{commands:?}");
        for command in commands {
            let parsed = Cli::command().try_get_matches_from(command.split_whitespace());
            assert!(parsed.is_ok(), "'{command}' does not parse: {parsed:?}");
        }
    }

    /// The start-here text names both sandboxes, each with what it gives and what it gives up
    /// (ADR 0021).
    #[test]
    fn the_start_here_text_names_both_sandboxes_with_their_trade_off() {
        let vm = START_HERE.find("the VM sandbox:").expect("the VM sandbox");
        let native = START_HERE
            .find("the native sandbox:")
            .expect("the native sandbox");
        assert!(START_HERE[vm..native].contains("no GPU"), "{START_HERE}");
        assert!(START_HERE[native..].contains("the GPU"), "{START_HERE}");
        assert!(
            START_HERE[native..].contains("no network out"),
            "{START_HERE}"
        );
    }

    #[test]
    fn the_root_help_ends_with_the_start_here_text() {
        let help = Cli::command().render_long_help().to_string();
        assert!(help.contains("Start here:"), "{help}");
        assert!(help.trim_end().ends_with("every error code."), "{help}");
    }

    /// Every command and flag has help text.
    #[test]
    fn every_command_and_argument_has_help_text() {
        fn check(command: &clap::Command, path: &str) {
            assert!(
                command.get_about().is_some(),
                "command '{path}' has no help text"
            );
            for arg in command.get_arguments() {
                let id = arg.get_id().as_str();
                if id == "help" || id == "version" {
                    continue;
                }
                assert!(arg.get_help().is_some(), "'{path} {id}' has no help text");
            }
            for sub in command.get_subcommands() {
                check(sub, &format!("{path} {}", sub.get_name()));
            }
        }
        check(&Cli::command(), "ampoule");
    }

    #[test]
    fn the_command_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_time_limit_is_a_whole_number_and_a_unit() {
        assert_eq!(parse_duration("500ms"), Ok(Duration::from_millis(500)));
        assert_eq!(parse_duration("2s"), Ok(Duration::from_secs(2)));
        assert_eq!(parse_duration("10m"), Ok(Duration::from_secs(600)));
        assert_eq!(parse_duration("1h"), Ok(Duration::from_secs(3600)));
        for wrong in ["10", "m", "1.5s", "10d", "0s", "-1s", ""] {
            assert!(parse_duration(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn json_is_wanted_only_before_the_programs_arguments() {
        let args = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(wants_json(
            args(&["ampoule", "--json", "run", "--", "x"]).into_iter()
        ));
        assert!(!wants_json(
            args(&["ampoule", "run", "--", "x", "--json"]).into_iter()
        ));
    }
}

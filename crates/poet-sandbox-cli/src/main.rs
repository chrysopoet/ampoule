//! The `poet-sandbox` command: runs a program in one of two sandboxes and reports what it was
//! allowed and did. It parses arguments, calls the `poet-sandbox` libraries and prints the answer,
//! following the command-line rules of the principles: `--json` for scripts, errors with stable
//! codes, and the exit codes they name.

mod cli;
mod dispatch;
mod error;
mod exec;
#[cfg(unix)]
mod kept;
mod native;
mod output;
mod readiness;
mod receipt;
mod schema;
#[cfg(unix)]
mod secret;
#[cfg(unix)]
mod seed;
mod session;
#[cfg(feature = "start-profile")]
mod start;
#[cfg(unix)]
mod toolchain;
#[cfg(unix)]
mod vm;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

use clap::Parser;

use cli::{Cli, Review};
use error::CliError;

/// The exit code when standard output is closed before everything was written.
const EXIT_OUTPUT_CLOSED: u8 = 141;

fn main() -> ExitCode {
    #[cfg(feature = "start-profile")]
    start::mark();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return parse_failure(error, wants_json(std::env::args_os())),
    };
    let as_json = cli.json;
    match dispatch::run(cli.command, as_json) {
        Ok(answer) => {
            if let Some(report) = &answer.report {
                // Without --json the report is for people, beside the program's own output.
                let _ = io::stderr().write_all(report.as_bytes());
            }
            if answer.json.is_null() {
                // The command wrote its own output as it came (`vm session`).
                return ExitCode::from(answer.exit);
            }
            let status = write_out(&if as_json {
                output::json_text(&answer.json)
            } else {
                answer.text
            });
            // A command that did only some of what it was asked says so in its exit code.
            #[cfg(feature = "start-profile")]
            start::emit();
            if answer.exit != 0 {
                return ExitCode::from(answer.exit);
            }
            status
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
            let _ = writeln!(
                io::stderr(),
                "poet-sandbox: could not write the result: {error}"
            );
            ExitCode::from(1)
        }
    }
}

/// One line on standard error: `poet-sandbox: <message>`, or a JSON object with the error's code.
fn report(error: &CliError, as_json: bool) {
    let line = if as_json {
        serde_json::json!({ "error": { "code": error.code(), "message": error.to_string() } })
            .to_string()
    } else {
        format!("poet-sandbox: {error}")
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use clap::CommandFactory;

    use super::cli::{parse_duration, START_HERE};
    use super::*;

    /// Every command the start-here text shows parses: its command names and its flags exist.
    #[test]
    fn the_start_here_text_shows_real_commands() {
        let commands: Vec<&str> = START_HERE
            .lines()
            .filter(|line| line.trim_start().starts_with("poet-sandbox "))
            // A command ends where its explanation begins: after two spaces.
            .map(|line| line.trim_start().split("  ").next().unwrap())
            .collect();
        assert!(commands.len() >= 2, "{commands:?}");
        for command in commands {
            let parsed = Cli::command().try_get_matches_from(command.split_whitespace());
            assert!(parsed.is_ok(), "'{command}' does not parse: {parsed:?}");
        }
    }

    /// The start-here text names both sandboxes, each with what it gives and what it gives up.
    #[test]
    fn the_start_here_text_names_both_sandboxes_with_their_trade_off() {
        let vm = START_HERE.find("the VM sandbox").expect("the VM sandbox");
        let native = START_HERE
            .find("the native sandbox")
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
        assert!(help.contains("Start here"), "{help}");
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
        check(&Cli::command(), "poet-sandbox");
    }

    #[test]
    fn the_command_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn cli_constraints_reject_invalid_flag_combinations() {
        let fail = |argv: &[&str]| {
            let res = Cli::try_parse_from(argv);
            assert!(res.is_err(), "expected parse failure for {argv:?}");
        };
        let ok = |argv: &[&str]| {
            let res = Cli::try_parse_from(argv);
            assert!(
                res.is_ok(),
                "expected parse success for {argv:?}: {:?}",
                res.err()
            );
        };

        // `apply` / `discard` top-level commands no longer accept dead `--yes`.
        fail(&["poet-sandbox", "apply", "--yes"]);
        fail(&["poet-sandbox", "discard", "--yes"]);

        // `run --apply --keep` conflict.
        fail(&["poet-sandbox", "run", "--apply", "--keep", "--", "true"]);
        ok(&["poet-sandbox", "run", "--apply", "--", "true"]);
        ok(&["poet-sandbox", "run", "--keep", "--", "true"]);

        // `vm session --seed` conflicts with `--kept`, while `--seed` with `--keep` stays valid.
        fail(&[
            "poet-sandbox",
            "vm",
            "session",
            "--workspace",
            ".",
            "--kept",
            "0123456789abcdef0123456789abcdef",
            "--seed",
            "target=0000000000000000000000000000000000000000000000000000000000000000",
        ]);
        ok(&[
            "poet-sandbox",
            "vm",
            "session",
            "--workspace",
            ".",
            "--keep",
            "--seed",
            "target=0000000000000000000000000000000000000000000000000000000000000000",
        ]);

        // `vm session --detect-dir` requires `--auto-detect`.
        fail(&[
            "poet-sandbox",
            "vm",
            "session",
            "--workspace",
            ".",
            "--detect-dir",
            "sub",
        ]);
        ok(&[
            "poet-sandbox",
            "vm",
            "session",
            "--workspace",
            ".",
            "--auto-detect",
            "--detect-dir",
            "sub",
        ]);

        // `swarm --cooldown` requires `--max-in-flight`.
        fail(&[
            "poet-sandbox",
            "swarm",
            "--input",
            "a",
            "--cooldown",
            "5ms",
            "--",
            "cat",
        ]);
        ok(&[
            "poet-sandbox",
            "swarm",
            "--input",
            "a",
            "--max-in-flight",
            "2",
            "--cooldown",
            "5ms",
            "--",
            "cat",
        ]);
    }

    #[test]
    fn a_time_limit_is_a_whole_number_and_a_unit() {
        assert_eq!(parse_duration("500ms"), Ok(Duration::from_millis(500)));
        assert_eq!(parse_duration("2s"), Ok(Duration::from_secs(2)));
        assert_eq!(parse_duration("10m"), Ok(Duration::from_secs(600)));
        assert_eq!(parse_duration("1h"), Ok(Duration::from_secs(3600)));
        for unit in ["m", "h"] {
            let scale = if unit == "m" { 60 } else { 3600 };
            let overflow = u64::MAX / scale + 1;
            assert!(parse_duration(&format!("{overflow}{unit}")).is_err());
        }
        let largest = Duration::from_secs(u64::MAX);
        assert_eq!(
            parse_duration(&format!("{}s", u64::MAX)).is_ok(),
            std::time::Instant::now().checked_add(largest).is_some()
        );
        for wrong in ["10", "m", "1.5s", "10d", "0s", "-1s", ""] {
            assert!(parse_duration(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn json_is_wanted_only_before_the_programs_arguments() {
        let args = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(wants_json(
            args(&["poet-sandbox", "--json", "vm", "run", "--", "x"]).into_iter()
        ));
        assert!(!wants_json(
            args(&["poet-sandbox", "vm", "run", "--", "x", "--json"]).into_iter()
        ));
    }
}

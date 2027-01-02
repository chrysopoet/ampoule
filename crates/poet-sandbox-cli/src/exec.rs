//! `poet-sandbox exec`: generic coding-agent command runner (ADR xrt9).
//!
//! Runs a simple or compound shell command inside poet-sandbox's VM sandbox with automatic
//! multi-language read-only build seeds (Rust, Go, Node, Python), optional output condensation via
//! `poet-filter`, and reviewable patch output, suitable for any coding agent or script.

use std::path::PathBuf;

use poet_sandbox_hook::host::{run_cli, CliRun, System};
use poet_sandbox_hook::{join_command_args, report_json, report_text};

use crate::error::CliError;
use crate::output::Answer;

/// Parsed CLI options for `poet-sandbox exec`.
pub struct Args {
    /// Working directory inside a Git repository (defaults to current working directory).
    pub dir: Option<PathBuf>,
    /// Extra outbound hosts allowed for this run.
    pub allow_hosts: Vec<String>,
    /// Disable automatic read-only build seeds.
    pub no_seed: bool,
    /// Disable optional `poet-filter` output condensation.
    pub no_condense: bool,
    /// Require an existing workspace policy instead of zero-config offline mode.
    pub require_policy: bool,
    /// Optional override for patches/receipts storage directory.
    pub data_dir: Option<PathBuf>,
    /// Shell command tokens joined and run via `sh -c`.
    pub command: Vec<String>,
}

/// Executes `poet-sandbox exec` through `poet-sandbox-hook`, invoking this `poet-sandbox` binary as
/// the sandbox host.
pub fn run(args: Args, as_json: bool) -> Result<Answer, CliError> {
    let system = System::discover(std::env::current_exe().ok());
    let report = run_cli(
        &system,
        CliRun {
            dir: args.dir,
            command: join_command_args(&args.command),
            data_dir: args.data_dir,
            allow_hosts: args.allow_hosts,
            use_seeds: !args.no_seed,
            no_condense: args.no_condense,
            require_policy: args.require_policy,
            as_json,
        },
    )?;
    let exit = report.exit.code().clamp(0, 255) as u8;
    let json = report_json(&report);
    let status = format!("{}\n", report_text(&report));
    Ok(Answer {
        exit,
        text: report.condensed.unwrap_or_default(),
        report: (!as_json).then_some(status),
        json,
    })
}

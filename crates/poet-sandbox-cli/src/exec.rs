//! `poet-sandbox exec`: generic coding-agent command runner (ADR xrt9).
//!
//! Runs a simple or compound shell command inside poet-sandbox's VM sandbox with automatic
//! multi-language read-only build seeds (Rust, Go, Node, Python), optional output condensation via
//! `condenser`, and reviewable patch output, suitable for any coding agent or script.

use std::io::{self, Write};
use std::path::PathBuf;

use poet_sandbox_hook::host::System;
use poet_sandbox_hook::{
    default_data_dir, find_program, join_command_args, report_json, report_text, run as hook_run,
    RunRequest, Stream,
};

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
    /// Disable optional `condenser` output condensation.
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
    let dir = args
        .dir
        .map_or_else(std::env::current_dir, Ok)
        .and_then(std::fs::canonicalize)
        .map_err(|e| CliError::Usage(format!("the folder cannot be used: {e}")))?;
    let data_dir = match args.data_dir {
        Some(path) => path,
        None => default_data_dir()?,
    };
    let sandbox = std::env::var_os("POET_SANDBOX_HOOK_BIN")
        .or_else(|| std::env::var_os("AMPOULE_HOOK_AMPOULE"))
        .or_else(|| std::env::var_os("SANDBOXED_AMPOULE"))
        .filter(|v| !v.is_empty() && v != "off")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .or_else(|| find_program(&[], "poet-sandbox"))
        .unwrap_or_else(|| PathBuf::from("poet-sandbox"));
    let condenser = find_program(
        &[
            "POET_SANDBOX_HOOK_FILTER",
            "POET_SANDBOX_HOOK_CONDENSER",
            "AMPOULE_HOOK_CONDENSER",
            "SANDBOXED_CONDENSER",
        ],
        "poet-filter",
    )
    .or_else(|| find_program(&[], "condenser"));
    let system = System { sandbox, condenser };
    let request = RunRequest {
        dir,
        command: join_command_args(&args.command),
        data_dir,
        condense: !as_json && !args.no_condense && system.condenser.is_some(),
        use_seeds: !args.no_seed,
        allow_hosts: args.allow_hosts,
        zero_config: !args.require_policy,
    };
    let report = hook_run(&system, &request, &mut |stream, text| {
        if as_json || stream == Stream::Stderr {
            let _ = write!(io::stderr(), "{text}");
        } else {
            let _ = write!(io::stdout(), "{text}");
            let _ = io::stdout().flush();
        }
    })?;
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

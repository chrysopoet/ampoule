//! Single-command VM runs: zero-config `poet-sandbox run` and scripted `poet-sandbox vm run`.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use poet_sandbox::{GuestCommand, GuestExit};
use poet_sandbox_policy::{parse, Source};
use serde_json::json;

use crate::error::CliError;
use crate::output::Answer;

use super::{
    apply_run, changes, document, ended, guest_subdir, here, parse_secret_grants, parse_seeds,
    passthrough, policy_line, prepare, progress, project_dir, read_policy, refusal_exit,
    refused_line, run_policy, say_created, usage_text,
};

/// What `vm run` was given.
pub struct Args {
    /// The project folder: the run copies it.
    pub workspace: PathBuf,
    /// Whether to make the workspace of the folder when it has none, with no question.
    pub init: bool,
    /// The policy file, or `None` to read it from standard input.
    pub policy: Option<PathBuf>,
    /// The command's time limit.
    pub timeout: Option<Duration>,
    /// Whether to apply the copy's changes to the project.
    pub apply: bool,
    /// The seeds, each `PATH=DIGEST` as given.
    pub seeds: Vec<String>,
    /// The command and its arguments.
    pub argv: Vec<OsString>,
}

/// What `poet-sandbox run` (zero-config VM run) was given.
pub struct QuickRunArgs {
    /// The project folder, or `None` for the current directory (or its enclosing Git root).
    pub workspace: Option<PathBuf>,
    /// The policy file, or `None` for the workspace policy or an auto-detected offline default.
    pub policy: Option<PathBuf>,
    /// Inline allowed hosts (`--allow-host`).
    pub allow_hosts: Vec<String>,
    /// Inline host-bound secrets (`--secret NAME=HOST[,HOST...]`).
    pub secrets: Vec<String>,
    /// Skip automatic toolchain detection when no policy file is used.
    pub no_detect: bool,
    /// The command's time limit.
    pub timeout: Option<Duration>,
    /// Whether to apply the copy's changes immediately instead of keeping them for review.
    pub apply: bool,
    /// Whether to keep the copy even when no reviewable changes were produced.
    pub keep: bool,
    /// The seeds, each `PATH=DIGEST` as given.
    pub seeds: Vec<String>,
    /// The command and its arguments.
    pub argv: Vec<OsString>,
}

/// Runs a command with zero configuration: auto-detects the Git root, silently initializes the
/// workspace via `poet-workspace`'s `locate_or_create`, auto-detects toolchains via
/// `poet-sandbox-packs` when no policy file exists, merges inline `--allow-host` / `--secret`
/// grants, and keeps pending changes so `poet-sandbox diff`, `poet-sandbox apply` and
/// `poet-sandbox discard` work end to end.
pub fn quick_run(
    args: QuickRunArgs,
    interrupted: Arc<AtomicBool>,
    as_json: bool,
) -> Result<Answer, CliError> {
    let seeds = parse_seeds(&args.seeds)?;
    let secret_grants = parse_secret_grants(&args.secrets)?;
    let start_dir = project_dir(args.workspace.clone())?;

    // Validate explicit policy and inline grants before creating any workspace.
    let explicit_policy = match &args.policy {
        Some(path) => {
            let mut file = parse(&read_policy(path)?)?;
            file.apply_inline_grants(&args.allow_hosts, &secret_grants)?;
            Some((Source::File(path.clone()), file))
        }
        None => {
            let mut probe = poet_sandbox_policy::default_file(1);
            probe.apply_inline_grants(&args.allow_hosts, &secret_grants)?;
            None
        }
    };

    let vm = here(interrupted.clone())?;
    let (workspace, created) = vm.locations().locate_or_create_workspace(&start_dir)?;
    if created {
        say_created(&workspace);
    }

    let (project, guest_dir) = if args.workspace.is_some() {
        (start_dir.clone(), None)
    } else {
        let root = fs::canonicalize(&workspace.dir).unwrap_or_else(|_| workspace.dir.clone());
        let dir = guest_subdir(&root, &start_dir);
        (root, dir)
    };

    let (source, file, detected) = match explicit_policy {
        Some((source, file)) => (source, file, Vec::new()),
        None => match vm.workspace_policy(&project).filter(|p| p.is_file()) {
            Some(path) => {
                let mut file = parse(&read_policy(&path)?)?;
                file.apply_inline_grants(&args.allow_hosts, &secret_grants)?;
                (Source::Workspace(path), file, Vec::new())
            }
            None => {
                let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
                let (mut file, detected) = poet_sandbox_policy::zero_config_file_in_dirs(
                    processors,
                    &[start_dir.as_path(), project.as_path()],
                    !args.no_detect,
                );
                file.apply_inline_grants(&args.allow_hosts, &secret_grants)?;
                (Source::Default, file, detected)
            }
        },
    };

    if !detected.is_empty() {
        let list: Vec<String> = detected
            .iter()
            .map(poet_sandbox_policy::Detected::reference)
            .collect();
        let _ = writeln!(
            io::stderr(),
            "poet-sandbox: auto-detected toolchains: {}",
            list.join(", ")
        );
    }

    // Validate toolchain references before preparing the VM.
    vm.packs(&file)?;
    let mut prepared = vm.prepare(&project, file, &source, &progress)?;
    for (path, digest) in seeds {
        prepared.add_seed(path, digest);
    }
    if !args.apply {
        prepared.keep_copy();
    }

    let command = GuestCommand {
        argv: args.argv,
        dir: guest_dir,
        timeout: args.timeout,
        interrupted: Some(interrupted.clone()),
        output: (!as_json).then(passthrough),
        ..GuestCommand::default()
    };
    let rules = prepared.request().rules.clone();
    let mut session = vm.open(prepared)?;
    let outcome = session.session().exec(command)?;
    let mut run = session.finish()?;
    if matches!(outcome.exit, GuestExit::Interrupted) {
        return Err(CliError::Supervisor(poet_proc::Error::Interrupted));
    }

    let refused = if args.apply {
        apply_run(&mut run)?
    } else {
        Vec::new()
    };
    let applied = args.apply && refused.is_empty();
    let kept_id = if !args.apply && (args.keep || !run.receipt.changeset.is_empty()) {
        Some(run.keep()?.to_string())
    } else {
        None
    };

    let line = policy_line(&rules, &run.receipt.decisions);
    let disposition = if let Some(id) = &kept_id {
        format!(
            "kept {id} (review with `poet-sandbox diff`, `poet-sandbox apply`, `poet-sandbox discard`)"
        )
    } else if applied {
        "applied to the project".to_string()
    } else if !refused.is_empty() {
        "applied in part".to_string()
    } else {
        "no changes".to_string()
    };
    let mut report = format!(
        "poet-sandbox: {}; changes: {}; {}; {}\n",
        ended(&outcome.exit),
        changes(&run.receipt),
        disposition,
        usage_text(&run.usage)
    );
    if let Some(line) = &line {
        report.push_str(&format!(
            "poet-sandbox: requests to hosts the policy does not allow were refused; pass --allow-host or put this line in the policy: {line}\n"
        ));
    }
    report.push_str(&refused_line(&refused));

    let mut json = document(Some(&outcome), &run, applied, &vm)?;
    json["policy_line"] = json!(line);
    json["kept"] = json!(kept_id);
    Ok(Answer {
        exit: refusal_exit(&refused),
        text: String::new(),
        report: Some(report),
        json,
    })
}

/// Runs `vm run`. `interrupted` is the flag Ctrl-C sets.
pub fn run(args: Args, interrupted: Arc<AtomicBool>, as_json: bool) -> Result<Answer, CliError> {
    let seeds = parse_seeds(&args.seeds)?;
    #[cfg(feature = "start-profile")]
    crate::start::mark();
    let vm = here(interrupted.clone())?;
    #[cfg(feature = "start-profile")]
    crate::start::mark();
    let (source, file) = run_policy(&vm, &args.policy, &args.workspace)?;
    #[cfg(feature = "start-profile")]
    crate::start::mark();
    let prepared = prepare(&vm, &args.workspace, args.init, file, &source, seeds)?;
    #[cfg(feature = "start-profile")]
    crate::start::mark();
    let command = GuestCommand {
        argv: args.argv,
        timeout: args.timeout,
        interrupted: Some(interrupted.clone()),
        // Without --json, the command's output is ours, as it comes; with it, the document holds it.
        output: (!as_json).then(passthrough),
        ..GuestCommand::default()
    };
    {
        let rules = prepared.request().rules.clone();
        // The packs are checked while the guest boots, and before the command runs: a session
        // dropped on a failed check is deleted.
        let mut session = vm.open(prepared)?;
        #[cfg(feature = "start-profile")]
        crate::start::boot();
        #[cfg(feature = "start-profile")]
        crate::start::mark();
        let outcome = session.session().exec(command)?;
        #[cfg(feature = "start-profile")]
        crate::start::mark();
        let mut run = session.finish()?;
        #[cfg(feature = "start-profile")]
        crate::start::mark();
        if matches!(outcome.exit, GuestExit::Interrupted) {
            // Ctrl-C: the copy is deleted when the run is dropped, and the command ends as
            // poet-sandbox's interruption (exit 130), as `poet-sandbox run` does.
            return Err(CliError::Supervisor(poet_proc::Error::Interrupted));
        }
        // Each path is written on its own: a refused one is named and the command exits 2.
        let refused = if args.apply {
            apply_run(&mut run)?
        } else {
            Vec::new()
        };
        let applied = args.apply && refused.is_empty();
        // Without --apply the copy is dropped at the end, which deletes it.
        let line = policy_line(&rules, &run.receipt.decisions);
        let mut report = format!(
            "poet-sandbox: {}; changes: {}; {}; {}\n",
            ended(&outcome.exit),
            changes(&run.receipt),
            if applied {
                "applied to the project"
            } else if refused.is_empty() {
                "not applied"
            } else {
                "applied in part"
            },
            usage_text(&run.usage)
        );
        if let Some(line) = &line {
            report.push_str(&format!(
                "poet-sandbox: requests to hosts the policy does not allow were refused; to allow them, put this line in the policy: {line}\n"
            ));
        }
        report.push_str(&refused_line(&refused));
        let mut json = document(Some(&outcome), &run, applied, &vm)?;
        #[cfg(feature = "start-profile")]
        crate::start::mark();
        json["policy_line"] = json!(line);
        Ok(Answer {
            exit: refusal_exit(&refused),
            // The output was written as it came.
            text: String::new(),
            report: Some(report),
            json,
        })
    }
}

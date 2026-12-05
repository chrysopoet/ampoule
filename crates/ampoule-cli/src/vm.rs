//! `ampoule vm run` (ADR 0009, ADR 0022): runs a command in the VM sandbox over a copy of a project. The
//! command finds the project's workspace, reads the policy, and composes the adapters; the rules are
//! in the libraries (`ampoule-sandbox`, `ampoule-policy`, `ampoule-data`).

use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ampoule_data::Workspace;
use ampoule_policy::{parse, Context, Policy};
use ampoule_sandbox::{Changeset, Error as SandboxError, GuestExit, Receipt};
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

/// What the command was given.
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
    /// The command and its arguments.
    pub argv: Vec<OsString>,
}

/// The policy's text: the file, or standard input. Standard input is never read from a terminal:
/// that is a request without its policy, which is a usage error.
fn policy_text(path: &Option<PathBuf>) -> Result<String, CliError> {
    match path {
        Some(path) => fs::read_to_string(path).map_err(|error| {
            CliError::Usage(format!(
                "the policy {} cannot be read ({error})",
                path.display()
            ))
        }),
        None => {
            if io::stdin().is_terminal() {
                return Err(CliError::Usage(
                    "no policy: give --policy FILE, or write the policy to standard input"
                        .to_string(),
                ));
            }
            let mut text = String::new();
            io::stdin().read_to_string(&mut text).map_err(|error| {
                CliError::Usage(format!("standard input cannot be read ({error})"))
            })?;
            Ok(text)
        }
    }
}

/// When set to `1`, the session is treated as a terminal, so tests can answer workroom's questions
/// through a pipe. For tests only.
const ASSUME_TERMINAL: &str = "AMPOULE_ASSUME_TERMINAL";

/// Whether the user can be asked a question: standard input and standard error are both a terminal.
fn interactive() -> bool {
    std::env::var_os(ASSUME_TERMINAL).is_some_and(|value| value == "1")
        || (io::stdin().is_terminal() && io::stderr().is_terminal())
}

/// The workspace of the project (ADR 0025). With `--init`, workroom's proposal is made when there
/// is none; on a terminal, workroom's questions are asked first; otherwise a folder with none is
/// refused. What was made is said on standard error.
fn workspace(
    locations: &ampoule_data::Locations,
    source: &Path,
    init: bool,
) -> Result<Workspace, CliError> {
    if init {
        let (workspace, created) = locations.locate_or_create_workspace(source)?;
        if created {
            say_created(&workspace);
        }
        return Ok(workspace);
    }
    match locations.workspace_of(source) {
        Err(ampoule_data::DataError::NoWorkspace { .. }) if interactive() => {
            let workspace = locations.create_workspace_asking(
                source,
                &mut io::stdin().lock(),
                &mut io::stderr(),
            )?;
            say_created(&workspace);
            Ok(workspace)
        }
        other => Ok(other?),
    }
}

fn say_created(workspace: &Workspace) {
    let _ = writeln!(
        io::stderr(),
        "ampoule: created workspace '{}' for {}",
        workspace.name,
        workspace.dir.display()
    );
}

/// Runs the command. `interrupted` is the flag Ctrl-C sets.
pub fn run(args: Args, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    let source = fs::canonicalize(&args.workspace).map_err(|error| {
        CliError::Usage(format!(
            "{} cannot be used ({error})",
            args.workspace.display()
        ))
    })?;
    // The policy is read and parsed first, so a request that fails at once makes no workspace.
    let text = policy_text(&args.policy)?;
    let file = parse(&text)?;
    let locations = ampoule_data::Locations::here()?;
    let workspace = workspace(&locations, &source, args.init)?;
    let secret = |name: &str| {
        locations
            .read_secret(&workspace, name)
            .map_err(|error| error.to_string())
    };
    let policy = Policy::from_file(
        file,
        &Context {
            home: locations.home(),
            secret: &secret,
        },
    )?;
    let image = locations.image_dir(&policy.image_digest)?;
    if !image.is_dir() {
        return Err(SandboxError::SandboxUnavailable {
            missing: format!(
                "the guest image {} (run image/build with its variant)",
                image.display()
            ),
            source: io::Error::from(io::ErrorKind::NotFound),
        }
        .into());
    }
    let exe = std::env::current_exe()
        .map_err(|error| CliError::Data(ampoule_data::DataError::Io(error)))?;
    let runner = ampoule_data::runner_beside(&exe);
    if !runner.is_file() {
        return Err(SandboxError::SandboxUnavailable {
            missing: format!(
                "the runner {} (it is installed beside ampoule)",
                runner.display()
            ),
            source: io::Error::from(io::ErrorKind::NotFound),
        }
        .into());
    }
    execute(
        args,
        source,
        policy,
        image,
        runner,
        &locations,
        &workspace,
        interrupted,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute(
    args: Args,
    source: PathBuf,
    policy: Policy,
    image: PathBuf,
    runner: PathBuf,
    locations: &ampoule_data::Locations,
    workspace: &Workspace,
    interrupted: Arc<AtomicBool>,
) -> Result<Answer, CliError> {
    use ampoule_clone::DiskCloner;
    use ampoule_krun::KrunMachine;
    use ampoule_process::System;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{GuestCommand, Request, Sandbox};

    // The run holds the workspace until it ends, so rename and delete are refused meanwhile.
    let _hold = locations.hold(workspace)?;
    let cloner = DiskCloner::new(locations.copies_dir(workspace)?);
    let folder = std::env::temp_dir();
    let egress = RelayEgress::new(folder.join("ampoule-relays"));
    let machine = KrunMachine::new(Box::new(System::new(interrupted.clone())), runner)
        .with_socket_folder(folder);
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::StampedImages,
        ampoule_agent::BUILD,
    );
    let request = Request {
        source,
        image,
        image_digest: policy.image_digest.clone(),
        grants: policy.grants,
        rules: policy.rules,
        memory_mib: policy.memory_mib,
        cpus: policy.cpus,
        command: GuestCommand {
            argv: args.argv,
            dir: None,
            env: vec![],
            timeout: None,
            interrupted: None,
        },
        timeout: args.timeout,
        interrupted: Some(interrupted),
    };
    // The key is read, or made, before the run, so a key that cannot be used costs no run.
    let key = ampoule_receipt::ReceiptKey::load_or_create(&locations.receipt_key_file())?;
    let mut run = sandbox.run(request)?;
    if matches!(run.outcome.exit, GuestExit::Interrupted) {
        // Ctrl-C: the copy is discarded when the run is dropped, and the command ends as ampoule's
        // interruption (exit 130), as `ampoule run` does.
        return Err(CliError::Ampoule(ampoule::Error::Interrupted));
    }
    let applied = if args.apply {
        run.workspace.apply()?;
        true
    } else {
        false
    };
    // Without --apply the copy is dropped here, which discards it.
    let receipt = &run.receipt;
    let outcome = &run.outcome;
    let text = String::from_utf8_lossy(&outcome.stdout).into_owned();
    let report = format!(
        "ampoule: {}; changes: {}; {}\n",
        ended(&outcome.exit),
        changes(&receipt.changeset),
        if applied {
            "applied to the project"
        } else {
            "not applied"
        }
    );
    Ok(Answer {
        text,
        report: Some(report),
        json: document(&run.outcome, &run.receipt, applied, &key)?,
    })
}

/// How a command ended, for people.
fn ended(exit: &GuestExit) -> String {
    match exit {
        GuestExit::Code(code) => format!("exit code {code}"),
        GuestExit::Signal(signal) => format!("killed by signal {signal}"),
        GuestExit::NotStarted(_) => "not started".to_string(),
        GuestExit::TimedOut => "stopped at its time limit".to_string(),
        GuestExit::Interrupted => "interrupted".to_string(),
    }
}

/// The changes as the report counts them.
fn changes(changes: &Changeset) -> String {
    format!(
        "{} added, {} changed, {} deleted",
        changes.added.len(),
        changes.changed.len(),
        changes.deleted.len()
    )
}

/// The `--json` document of a run, as `ampoule schema` describes it: the receipt in the receipt
/// crate's form, and its signature with the user's key (ADR 0019).
fn document(
    outcome: &ampoule_sandbox::GuestOutcome,
    receipt: &Receipt,
    applied: bool,
    key: &ampoule_receipt::ReceiptKey,
) -> Result<Json, CliError> {
    let receipt = ampoule_receipt::receipt_json(receipt);
    let signature = key.sign(&receipt)?;
    Ok(json!({
        "outcome": {
            "exit": ampoule_receipt::exit_json(&outcome.exit),
            "stdout": String::from_utf8_lossy(&outcome.stdout),
            "stderr": String::from_utf8_lossy(&outcome.stderr),
            "truncated": outcome.truncated,
        },
        "changeset": receipt["changeset"].clone(),
        "receipt": receipt,
        "signature": signature,
        "applied": applied,
    }))
}

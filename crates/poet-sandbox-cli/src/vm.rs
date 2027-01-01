//! `ampoule vm run`, `vm session` and `vm shell`: run commands in the
//! VM sandbox over a copy of a project. The command reads the policy, finds or makes the project's
//! workspace, asking on a terminal, and prints; the composition is `ampoule-vm`'s, and
//! the rules are in the libraries (`ampoule-sandbox`, `ampoule-policy`, `ampoule-data`).

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use poet_sandbox::{
    Adoption, CloneCommand, CloneEnd, ClonePriority, CloneSource, Decision, ForkId, ForkRequest,
    GuestCommand, GuestExit, KeepOutcome, OutputSink, Receipt, Stream,
};
use poet_sandbox_data::Workspace;
use poet_sandbox_policy::{parse, PolicyFile, Source};
use poet_sandbox_vm::{Event, Prepared, Vm};
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;
use crate::session::{error_event, output_event, parse_line, refused_event, Line, Utf8Pieces};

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
    /// The seeds, each `PATH=DIGEST` as given.
    pub seeds: Vec<String>,
    /// The command and its arguments.
    pub argv: Vec<OsString>,
}

/// The seeds `given`, each `PATH=DIGEST`, as a path and a digest. The path is relative to the
/// project and the digest is a SHA-256, by the core's rules; anything else is a usage error, before
/// anything is read or made.
pub(crate) fn parse_seeds(given: &[String]) -> Result<Vec<(String, String)>, CliError> {
    given
        .iter()
        .map(|text| {
            let (path, digest) = text.rsplit_once('=').ok_or_else(|| {
                CliError::Usage(format!(
                    "--seed '{text}' is not PATH=DIGEST; `ampoule seed list` shows the digests"
                ))
            })?;
            if !poet_sandbox::is_seed_path(path) {
                return Err(CliError::Usage(format!(
                    "--seed '{text}': the path must be relative to the project, with no `..`"
                )));
            }
            if !poet_sandbox::is_sha256(digest) {
                return Err(CliError::Usage(format!(
                    "--seed '{text}': the digest must be 64 lowercase hex digits, as `ampoule seed list` shows"
                )));
            }
            Ok((path.to_string(), digest.to_string()))
        })
        .collect()
}

/// The text of the policy file at `path`.
fn read_policy(path: &Path) -> Result<String, CliError> {
    fs::read_to_string(path).map_err(|error| {
        CliError::Usage(format!(
            "the policy {} cannot be read ({error})",
            path.display()
        ))
    })
}

/// The default policy, said on standard error so the user knows what the run was given.
fn default_policy() -> Result<PolicyFile, CliError> {
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let file = poet_sandbox_policy::default_file(processors);
    let _ = writeln!(
        io::stderr(),
        "ampoule: no policy given: the default, the workspace alone with no host",
    );
    Ok(file)
}

/// Reads the policy `source` names, and says on standard error when it is the default.
fn read_source(source: &Source) -> Result<PolicyFile, CliError> {
    match source {
        Source::File(path) | Source::Workspace(path) => Ok(parse(&read_policy(path)?)?),
        Source::StandardInput => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text).map_err(|error| {
                CliError::Usage(format!("standard input cannot be read ({error})"))
            })?;
            Ok(parse(&text)?)
        }
        Source::Default => default_policy(),
    }
}

/// The policy of `vm run`: the file; with none, standard input when it is not a
/// terminal; then the workspace's policy; then the default.
fn run_policy(
    vm: &Vm,
    path: &Option<PathBuf>,
    dir: &Path,
) -> Result<(Source, PolicyFile), CliError> {
    let source = Source::find(
        path.as_deref(),
        !stdin_is_terminal(),
        vm.workspace_policy(dir).as_deref(),
    );
    let file = read_source(&source)?;
    Ok((source, file))
}

/// The policy of `vm session` and `vm shell`: the file, the workspace's policy, or the
/// default; standard input carries the commands or the terminal.
fn session_policy(
    vm: &Vm,
    path: &Option<PathBuf>,
    dir: &Path,
) -> Result<(Source, PolicyFile), CliError> {
    let source = Source::find(path.as_deref(), false, vm.workspace_policy(dir).as_deref());
    let file = read_source(&source)?;
    Ok((source, file))
}

/// Whether standard input is a terminal, or stands in for one in a test (see [`ASSUME_TERMINAL`]).
fn stdin_is_terminal() -> bool {
    std::env::var_os(ASSUME_TERMINAL).is_some_and(|value| value == "1") || io::stdin().is_terminal()
}

/// When set to `1`, the session is treated as a terminal, so tests can answer workroom's questions
/// through a pipe. For tests only.
const ASSUME_TERMINAL: &str = "AMPOULE_ASSUME_TERMINAL";

/// Whether the user can be asked a question: standard input and standard error are both a terminal.
pub(crate) fn interactive() -> bool {
    std::env::var_os(ASSUME_TERMINAL).is_some_and(|value| value == "1")
        || (io::stdin().is_terminal() && io::stderr().is_terminal())
}

/// The workspace of the project. With `--init`, workroom's proposal is made when there
/// is none; on a terminal, workroom's questions are asked first; otherwise a folder with none is
/// refused. What was made is said on standard error.
fn workspace(
    locations: &poet_sandbox_data::Locations,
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
        Err(poet_sandbox_data::DataError::NoWorkspace { .. }) if interactive() => {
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

/// What a run and a sandbox session both start from: the project, its policy and workspace, and
/// Shows a step of the preparation on standard error.
fn progress(event: Event<'_>) {
    let _ = match event {
        Event::Pack(line) => writeln!(io::stderr(), "ampoule: {line}"),
    };
}

/// Checks the policy's packs, finds or makes the workspace of `dir` (asking on a terminal), then lets
/// `ampoule-vm` prepare the rest, with the seeds `seeds`, which the session checks as it opens. A
/// pack that cannot be named is refused before a workspace is made.
fn prepare(
    vm: &Vm,
    dir: &Path,
    init: bool,
    file: PolicyFile,
    source: &Source,
    seeds: Vec<(String, String)>,
) -> Result<Prepared, CliError> {
    vm.packs(&file)?;
    let project = fs::canonicalize(dir)
        .map_err(|error| CliError::Usage(format!("{} cannot be used ({error})", dir.display())))?;
    workspace(vm.locations(), &project, init)?;
    let mut prepared = vm.prepare(&project, file, source, &progress)?;
    for (path, digest) in seeds {
        prepared.add_seed(path, digest);
    }
    Ok(prepared)
}

/// A sink that writes a command's output to ampoule's own streams as it comes.
fn passthrough() -> OutputSink {
    OutputSink::new(|stream, data| {
        let _ = match stream {
            Stream::Stdout => io::stdout().lock().write_all(data),
            Stream::Stderr => io::stderr().lock().write_all(data),
        };
    })
}

/// How long the install world gives one pack's installer.
const INSTALL_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The VM sandbox as the command composes it: this user's, with `ampoule-install`'s install world
/// on its own VM sandbox, so a pack the machine does not keep is built by potion's installer.
pub fn here(interrupted: Arc<AtomicBool>) -> Result<Vm, CliError> {
    let world = poet_sandbox_install::VmInstallWorld::new(
        Vm::here(interrupted.clone())?,
        INSTALL_TIME_LIMIT,
    );
    Ok(Vm::here(interrupted)?.with_install_world(Box::new(world)))
}

/// What `ampoule run` (zero-config VM run) was given.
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

/// Parses `--secret NAME=HOST[,HOST...]` flags into `(name, hosts)` pairs before any workspace is
/// created. Secret values are never accepted on the command line.
pub(crate) fn parse_secret_grants(
    given: &[String],
) -> Result<Vec<(String, Vec<String>)>, CliError> {
    given
        .iter()
        .map(|text| {
            let (name, raw_hosts) = text.split_once('=').ok_or_else(|| {
                CliError::Usage(format!(
                    "--secret '{text}' must be NAME=HOST[,HOST...]; store the value with `ampoule secret set NAME`"
                ))
            })?;
            if name.is_empty() {
                return Err(CliError::Usage(format!(
                    "--secret '{text}' has an empty secret name; use NAME=HOST[,HOST...]"
                )));
            }
            let hosts: Vec<String> = raw_hosts.split(',').map(str::to_string).collect();
            if hosts.is_empty() || hosts.iter().any(String::is_empty) {
                return Err(CliError::Usage(format!(
                    "--secret '{text}' must bind to one or more exact hosts: NAME=HOST[,HOST...]"
                )));
            }
            Ok((name.to_string(), hosts))
        })
        .collect()
}

/// Computes the guest working directory when a zero-config run starts from a subdirectory of the
/// project's Git root.
fn guest_subdir(root: &Path, start: &Path) -> Option<String> {
    let rel = start.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in rel.components() {
        if let std::path::Component::Normal(part) = component {
            parts.push(part.to_str()?);
        } else {
            return None;
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!(
            "{}/{}",
            poet_sandbox::WORKSPACE_GUEST_PATH,
            parts.join("/")
        ))
    }
}

/// Runs a command with zero configuration: auto-detects the Git root, silently initializes the
/// workspace via workroom's `locate_or_create`, auto-detects toolchains via `ampoule-packs` when
/// no policy file exists, merges inline `--allow-host` / `--secret` grants, and keeps pending
/// changes so `ampoule diff`, `ampoule apply` and `ampoule discard` work end to end.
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
            "ampoule: auto-detected toolchains: {}",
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
        format!("kept {id} (review with `ampoule diff`, `ampoule apply`, `ampoule discard`)")
    } else if applied {
        "applied to the project".to_string()
    } else if !refused.is_empty() {
        "applied in part".to_string()
    } else {
        "no changes".to_string()
    };
    let mut report = format!(
        "ampoule: {}; changes: {}; {}; {}\n",
        ended(&outcome.exit),
        changes(&run.receipt),
        disposition,
        usage_text(&run.usage)
    );
    if let Some(line) = &line {
        report.push_str(&format!(
            "ampoule: requests to hosts the policy does not allow were refused; pass --allow-host or put this line in the policy: {line}\n"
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

/// Shared zero-config options for `session run`, `swarm`, and `fork`.
pub struct ZeroConfigVmArgs {
    pub workspace: Option<PathBuf>,
    pub policy: Option<PathBuf>,
    pub allow_hosts: Vec<String>,
    pub secrets: Vec<String>,
    pub no_detect: bool,
    pub timeout: Option<Duration>,
    pub argv: Vec<OsString>,
}

struct PreparedZeroConfig {
    vm: Vm,
    project: PathBuf,
    guest_dir: Option<String>,
    prepared: Prepared,
}

fn prepare_zero_config(
    args: &ZeroConfigVmArgs,
    interrupted: Arc<AtomicBool>,
) -> Result<PreparedZeroConfig, CliError> {
    let secret_grants = parse_secret_grants(&args.secrets)?;
    let start_dir = project_dir(args.workspace.clone())?;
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
    let vm = here(interrupted)?;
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
            "ampoule: auto-detected toolchains: {}",
            list.join(", ")
        );
    }
    vm.packs(&file)?;
    let prepared = vm.prepare(&project, file, &source, &progress)?;
    Ok(PreparedZeroConfig {
        vm,
        project,
        guest_dir,
        prepared,
    })
}

/// `ampoule session run`: runs another command inside the current project's latest kept copy (or
/// an explicit `--id`, or a fresh kept copy if none exists yet), keeping the copy for subsequent
/// checkpoints, rewinds, commands, `ampoule diff`, `ampoule apply` and `ampoule discard`.
pub fn session_run(
    id: Option<String>,
    args: ZeroConfigVmArgs,
    interrupted: Arc<AtomicBool>,
    as_json: bool,
) -> Result<Answer, CliError> {
    if let Some(raw) = &id {
        let probe = poet_sandbox_vm::Vm::here(interrupted.clone())?;
        let start_dir = project_dir(args.workspace.clone())?;
        let _ = crate::kept::latest_kept_for(
            &probe.kept(),
            probe.locations(),
            Some(raw.clone()),
            &start_dir,
        )?;
    }
    let PreparedZeroConfig {
        vm,
        project,
        guest_dir,
        mut prepared,
    } = prepare_zero_config(&args, interrupted.clone())?;
    let existing = crate::kept::latest_kept_for(&vm.kept(), vm.locations(), id, &project)?;
    if existing.is_none() {
        prepared.keep_copy();
    }
    let command = GuestCommand {
        argv: args.argv,
        dir: guest_dir,
        timeout: args.timeout,
        interrupted: Some(interrupted),
        output: (!as_json).then(passthrough),
        ..GuestCommand::default()
    };
    let rules = prepared.request().rules.clone();
    let mut session = match &existing {
        Some(info) => vm.open_kept(&info.id, prepared)?,
        None => vm.open(prepared)?,
    };
    let outcome = session.session().exec(command)?;
    let run = session.finish()?;
    if matches!(outcome.exit, GuestExit::Interrupted) {
        return Err(CliError::Supervisor(poet_proc::Error::Interrupted));
    }
    let kept_id = run.keep()?.to_string();
    let line = policy_line(&rules, &run.receipt.decisions);
    let mut report = format!(
        "ampoule: {}; changes: {}; kept {} (checkpoint with `ampoule session checkpoint`, review with `ampoule diff`); {}\n",
        ended(&outcome.exit),
        changes(&run.receipt),
        kept_id,
        usage_text(&run.usage)
    );
    if let Some(line) = &line {
        report.push_str(&format!(
            "ampoule: requests to hosts the policy does not allow were refused; pass --allow-host or put this line in the policy: {line}\n"
        ));
    }
    let mut json = document(Some(&outcome), &run, false, &vm)?;
    json["policy_line"] = json!(line);
    json["kept"] = json!(kept_id);
    Ok(Answer {
        exit: 0,
        text: String::new(),
        report: Some(report),
        json,
    })
}

fn outcome_json(outcome: &poet_sandbox::GuestOutcome) -> Json {
    json!({
        "exit": poet_sandbox_receipt::exit_json(&outcome.exit),
        "stdout": String::from_utf8_lossy(&outcome.stdout),
        "stderr": String::from_utf8_lossy(&outcome.stderr),
        "truncated": outcome.truncated,
    })
}

fn clone_fields_json(vm: &Vm, end: &CloneEnd) -> Result<(Json, Json, Json, Json, Json), CliError> {
    let receipt = vm.receipt_json(&end.receipt)?;
    let signature = vm.sign(&receipt)?;
    let changeset = receipt["changeset"].clone();
    Ok((
        outcome_json(&end.outcome),
        usage_json(&end.usage),
        changeset,
        receipt,
        signature,
    ))
}

fn swarm_clones_json(
    vm: &Vm,
    inputs: &[String],
    results: Vec<Result<CloneEnd, poet_sandbox::Error>>,
) -> Result<(Vec<Json>, String), CliError> {
    let mut clones = Vec::with_capacity(results.len());
    let mut text = String::new();
    for (index, (input, result)) in inputs.iter().zip(results).enumerate() {
        match result {
            Ok(end) => {
                let stdout = String::from_utf8_lossy(&end.outcome.stdout);
                let (outcome, usage, changeset, receipt, signature) = clone_fields_json(vm, &end)?;
                text.push_str(&format!(
                    "[{index}] {}  {}\n",
                    ended(&end.outcome.exit),
                    stdout.trim_end_matches('\n')
                ));
                clones.push(json!({
                    "index": index,
                    "input": input,
                    "outcome": outcome,
                    "usage": usage,
                    "changeset": changeset,
                    "receipt": receipt,
                    "signature": signature,
                }));
            }
            Err(error) => {
                let cli = CliError::Sandbox(error);
                text.push_str(&format!("[{index}] error ({}): {cli}\n", cli.code()));
                clones.push(json!({
                    "index": index,
                    "input": input,
                    "error": {
                        "code": cli.code(),
                        "message": cli.to_string(),
                    },
                }));
            }
        }
    }
    Ok((clones, text))
}

/// `ampoule swarm`: boots one warm VM world until the command reads standard input, then fans out
/// parallel clones — one per `--input` / `--inputs-file` entry — returning each clone's outcome,
/// usage, changeset and signed receipt.
pub fn swarm_cmd(
    args: ZeroConfigVmArgs,
    writable: bool,
    mut inputs: Vec<String>,
    inputs_file: Option<PathBuf>,
    wave: Option<poet_sandbox::SwarmWave>,
    interrupted: Arc<AtomicBool>,
) -> Result<Answer, CliError> {
    if let Some(path) = inputs_file {
        let content = fs::read_to_string(&path).map_err(|error| {
            CliError::Usage(format!(
                "cannot read --inputs-file {}: {error}",
                path.display()
            ))
        })?;
        for line in content.lines() {
            if !line.is_empty() {
                inputs.push(line.to_string());
            }
        }
    }
    if inputs.is_empty() {
        return Err(CliError::Usage(
            "give at least one --input TEXT or --inputs-file FILE".to_string(),
        ));
    }
    let started = Instant::now();
    let PreparedZeroConfig {
        vm,
        guest_dir,
        prepared,
        ..
    } = prepare_zero_config(&args, interrupted.clone())?;
    let warm = GuestCommand {
        argv: args.argv,
        dir: guest_dir,
        timeout: args.timeout,
        interrupted: Some(interrupted.clone()),
        ..GuestCommand::default()
    };
    let mut opened = vm.open(prepared)?;
    let kept = if writable {
        opened.session().keep_writable(warm)?
    } else {
        opened.session().keep(warm)?
    };
    let KeepOutcome::Kept(source) = kept else {
        let _ = opened.finish();
        return Err(CliError::Usage(
            "the command exited before reading standard input, so no warm world could be kept for cloning"
                .to_string(),
        ));
    };
    let clone_cmds: Vec<CloneCommand> = inputs
        .iter()
        .map(|input| CloneCommand {
            input: input.as_bytes().to_vec(),
            timeout: args.timeout,
            interrupted: Some(interrupted.clone()),
            priority: ClonePriority::Utility,
        })
        .collect();
    let results = match wave {
        Some(wave) => opened.session().swarm_paced(&source, clone_cmds, wave)?,
        None => opened.session().swarm(&source, clone_cmds)?,
    };
    let _ = opened.finish()?;
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (clones, text) = swarm_clones_json(&vm, &inputs, results)?;
    let report = format!(
        "ampoule: swarm ran {} clones from {} ({:.1} MiB warm state, {}ms)\n",
        clones.len(),
        &source.digest[..12],
        source.memory as f64 / 1048576.0,
        elapsed_ms
    );
    Ok(Answer {
        exit: 0,
        text,
        report: Some(report),
        json: json!({
            "source_digest": source.digest,
            "kept_memory_bytes": source.memory,
            "writable": writable,
            "elapsed_ms": elapsed_ms,
            "clones": clones,
        }),
    })
}

/// `ampoule fork`: boots one warm VM world, speculatively forks it on `--call`, and adopts it
/// against `--actual` (which defaults to `--call`), demonstrating hit/miss adoption with signed
/// receipts.
pub fn fork_cmd(
    args: ZeroConfigVmArgs,
    writable: bool,
    call: String,
    actual: Option<String>,
    priority: ClonePriority,
    interrupted: Arc<AtomicBool>,
) -> Result<Answer, CliError> {
    let started = Instant::now();
    let PreparedZeroConfig {
        vm,
        guest_dir,
        prepared,
        ..
    } = prepare_zero_config(&args, interrupted.clone())?;
    let warm = GuestCommand {
        argv: args.argv,
        dir: guest_dir,
        timeout: args.timeout,
        interrupted: Some(interrupted.clone()),
        ..GuestCommand::default()
    };
    let mut opened = vm.open(prepared)?;
    let kept = if writable {
        opened.session().keep_writable(warm)?
    } else {
        opened.session().keep(warm)?
    };
    let KeepOutcome::Kept(source) = kept else {
        let _ = opened.finish();
        return Err(CliError::Usage(
            "the command exited before reading standard input, so no warm world could be kept for forking"
                .to_string(),
        ));
    };
    let fork_id = opened.session().fork(
        &source,
        ForkRequest {
            call: call.as_bytes().to_vec(),
            timeout: args.timeout,
            priority,
        },
    )?;
    let actual_call = actual.unwrap_or(call);
    let adoption = opened.session().adopt(fork_id, actual_call.as_bytes())?;
    let _ = opened.finish()?;
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match adoption {
        Adoption::Matched(end) => {
            let text = String::from_utf8_lossy(&end.outcome.stdout).into_owned();
            let (outcome, usage, changeset, receipt, signature) = clone_fields_json(&vm, &end)?;
            let report = format!(
                "ampoule: fork {} matched ({}, {}ms)\n",
                fork_id.number(),
                ended(&end.outcome.exit),
                elapsed_ms
            );
            Ok(Answer {
                exit: 0,
                text,
                report: Some(report),
                json: json!({
                    "source_digest": source.digest,
                    "kept_memory_bytes": source.memory,
                    "writable": writable,
                    "fork": fork_id.number(),
                    "matched": true,
                    "reason": null,
                    "elapsed_ms": elapsed_ms,
                    "outcome": outcome,
                    "usage": usage,
                    "changeset": changeset,
                    "receipt": receipt,
                    "signature": signature,
                }),
            })
        }
        Adoption::Missed(miss) => {
            let report = format!(
                "ampoule: fork {} missed ({}, {}ms)\n",
                fork_id.number(),
                miss.as_str(),
                elapsed_ms
            );
            Ok(Answer {
                exit: 0,
                text: String::new(),
                report: Some(report),
                json: json!({
                    "source_digest": source.digest,
                    "kept_memory_bytes": source.memory,
                    "writable": writable,
                    "fork": fork_id.number(),
                    "matched": false,
                    "reason": miss.as_str(),
                    "elapsed_ms": elapsed_ms,
                    "outcome": null,
                    "usage": null,
                    "changeset": null,
                    "receipt": null,
                    "signature": null,
                }),
            })
        }
    }
}

/// Runs the command. `interrupted` is the flag Ctrl-C sets.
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
            // ampoule's interruption (exit 130), as `ampoule run` does.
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
            "ampoule: {}; changes: {}; {}; {}\n",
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
                "ampoule: requests to hosts the policy does not allow were refused; to allow them, put this line in the policy: {line}\n"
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

/// Applies a run's reviewed changes to the project, a path at a time. The paths that were
/// refused are returned as `path (code)`, and the caller says so and exits 2.
fn apply_run(run: &mut poet_sandbox::Run) -> Result<Vec<String>, CliError> {
    let applied = run.apply()?;
    Ok(applied
        .refused
        .iter()
        .map(|refusal| {
            format!(
                "{} ({})",
                refusal.path.display(),
                refusal.error.code().as_str()
            )
        })
        .collect())
}

/// The line on standard error for the paths an apply refused; empty when none was.
fn refused_line(refused: &[String]) -> String {
    if refused.is_empty() {
        String::new()
    } else {
        format!(
            "ampoule: left out of the project, refused: {}\n",
            refused.join(", ")
        )
    }
}

/// The exit code of a command whose apply refused a path: 2, or 0 when none was refused.
fn refusal_exit(refused: &[String]) -> u8 {
    if refused.is_empty() {
        0
    } else {
        2
    }
}

/// What `vm session` was given.
pub struct SessionArgs {
    /// The project folder.
    pub workspace: PathBuf,
    /// Whether to make the workspace of the folder when it has none.
    pub init: bool,
    /// The policy file, or `None` for the default policy.
    pub policy: Option<PathBuf>,
    /// Additional allowed outbound hosts (`--allow-host`).
    pub allow_hosts: Vec<String>,
    /// Auto-detect project toolchains when no policy file is present.
    pub auto_detect: bool,
    /// Additional directories to scan for toolchain manifests before `workspace`.
    pub detect_dirs: Vec<PathBuf>,
    /// Additional toolchains (`KIND` or `KIND@VERSION`) ensured when no policy file is present.
    pub toolchains: Vec<String>,
    /// Whether to apply the changes at the end.
    pub apply: bool,
    /// Whether to keep the copy at the end.
    pub keep: bool,
    /// The kept copy to open on, in place of a new copy.
    pub kept: Option<String>,
    /// The seeds, each `PATH=DIGEST` as given.
    pub seeds: Vec<String>,
}

/// Writes one event as one line of standard output.
fn emit(out: &Mutex<io::Stdout>, event: &Json) -> Result<(), CliError> {
    let mut out = out.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    writeln!(out, "{event}")
        .and_then(|()| out.flush())
        .map_err(|error| CliError::Data(poet_sandbox_data::DataError::Io(error)))
}

/// How often the sandbox session looks at Ctrl-C while it waits for the next line.
const LINE_POLL: Duration = Duration::from_millis(50);

/// Runs a sandbox session: one command per line of standard input, one event per line of
/// standard output, and the run's document at the end of input. Everything is written as it comes;
/// the answer is empty.
pub fn session(args: SessionArgs, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    let seeds = parse_seeds(&args.seeds)?;
    // A kept copy was made without seeds, and a later session would open it without them.
    if !seeds.is_empty() && args.kept.is_some() {
        return Err(CliError::Usage(
            "--seed cannot be given with --kept: a kept copy opens as it was left".to_string(),
        ));
    }
    let vm = here(interrupted.clone())?;
    let kept_id = match &args.kept {
        Some(id) => Some(poet_sandbox::KeptId::parse(id).ok_or_else(|| {
            CliError::Usage(format!(
                "'{id}' is not a kept copy's id; `ampoule kept list` shows them"
            ))
        })?),
        None => None,
    };
    let (source, mut file) = if args.policy.is_none()
        && (args.auto_detect || !args.toolchains.is_empty())
        && vm
            .workspace_policy(&args.workspace)
            .filter(|p| p.is_file())
            .is_none()
    {
        let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut dirs: Vec<&Path> = args.detect_dirs.iter().map(PathBuf::as_path).collect();
        dirs.push(args.workspace.as_path());
        let (mut file, mut detected) =
            poet_sandbox_policy::zero_config_file_in_dirs(processors, &dirs, args.auto_detect);
        poet_sandbox_policy::ensure_toolchains(&mut file, &mut detected, &args.toolchains)?;
        if !detected.is_empty() {
            let list: Vec<String> = detected
                .iter()
                .map(poet_sandbox_policy::Detected::reference)
                .collect();
            let _ = writeln!(
                io::stderr(),
                "ampoule: auto-detected toolchains: {}",
                list.join(", ")
            );
        }
        (Source::Default, file)
    } else {
        session_policy(&vm, &args.policy, &args.workspace)?
    };
    if !args.allow_hosts.is_empty() {
        file.apply_inline_grants(&args.allow_hosts, &[])?;
    }
    let mut prepared = prepare(&vm, &args.workspace, args.init, file, &source, seeds)?;
    if args.keep {
        prepared.keep_copy();
    }
    let out = Arc::new(Mutex::new(io::stdout()));
    // Lines are read on a thread of their own, so Ctrl-C is seen while the session waits for one.
    let (lines, incoming) = std::sync::mpsc::channel::<io::Result<String>>();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let flag = interrupted.clone();
    {
        let rules = prepared.request().rules.clone();
        let mut opened = match &kept_id {
            Some(id) => vm.open_kept(id, prepared)?,
            None => vm.open(prepared)?,
        };
        let session = opened.session();
        let mut number = 0usize;
        let mut line_number = 0usize;
        let mut kept_sources: HashMap<String, CloneSource> = HashMap::new();
        let mut fork_ids: HashMap<u64, ForkId> = HashMap::new();
        loop {
            if flag.load(Ordering::SeqCst) {
                // The session is dropped, which deletes it.
                return Err(CliError::Supervisor(poet_proc::Error::Interrupted));
            }
            let raw = match incoming.recv_timeout(LINE_POLL) {
                Ok(line) => line.map_err(|error| {
                    CliError::Usage(format!("standard input cannot be read ({error})"))
                })?,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            };
            line_number += 1;
            if raw.trim().is_empty() {
                continue;
            }
            let parsed = match parse_line(&raw) {
                Ok(line) => line,
                Err(message) => {
                    emit(&out, &refused_event(line_number, &message))?;
                    continue;
                }
            };
            match parsed {
                Line::Exec(line) => {
                    let pieces =
                        Arc::new(Mutex::new([Utf8Pieces::default(), Utf8Pieces::default()]));
                    let (sink_out, sink_pieces) = (out.clone(), pieces.clone());
                    let command = GuestCommand {
                        argv: line.argv,
                        dir: line.dir,
                        env: line.env,
                        timeout: line.timeout,
                        interrupted: Some(flag.clone()),
                        output: Some(OutputSink::new(move |stream, data| {
                            let text = sink_pieces.lock().unwrap_or_else(|p| p.into_inner())
                                [stream_index(stream)]
                            .push(data);
                            if !text.is_empty() {
                                let _ = emit(&sink_out, &output_event(number, stream, &text));
                            }
                        })),
                    };
                    let before = session.decisions().len();
                    let outcome = session.exec(command)?;
                    let line = policy_line(&rules, &session.decisions()[before..]);
                    if matches!(outcome.exit, GuestExit::Interrupted) {
                        return Err(CliError::Supervisor(poet_proc::Error::Interrupted));
                    }
                    for stream in [Stream::Stdout, Stream::Stderr] {
                        let rest = pieces.lock().unwrap_or_else(|p| p.into_inner())
                            [stream_index(stream)]
                        .finish();
                        if !rest.is_empty() {
                            emit(&out, &output_event(number, stream, &rest))?;
                        }
                    }
                    let exited = json!({
                        "event": "exited",
                        "command": number,
                        "exit": poet_sandbox_receipt::exit_json(&outcome.exit),
                        "truncated": outcome.truncated,
                        "policy_line": line,
                    });
                    emit(&out, &exited)?;
                    number += 1;
                }
                Line::Checkpoint { name } => match session.checkpoint(&name) {
                    Ok(info) => {
                        emit(
                            &out,
                            &json!({
                                "event": "checkpointed",
                                "name": info.name,
                                "made": info.made,
                                "pending": info.pending,
                            }),
                        )?;
                    }
                    Err(error) => {
                        let cli = CliError::Sandbox(error);
                        emit(
                            &out,
                            &error_event(line_number, cli.code(), &cli.to_string()),
                        )?;
                    }
                },
                Line::Checkpoints => match session.checkpoints() {
                    Ok(list) => {
                        let rows: Vec<Json> = list
                            .into_iter()
                            .map(|cp| {
                                json!({
                                    "name": cp.name,
                                    "made": cp.made,
                                    "pending": cp.pending,
                                })
                            })
                            .collect();
                        emit(
                            &out,
                            &json!({
                                "event": "checkpoints",
                                "checkpoints": rows,
                            }),
                        )?;
                    }
                    Err(error) => {
                        let cli = CliError::Sandbox(error);
                        emit(
                            &out,
                            &error_event(line_number, cli.code(), &cli.to_string()),
                        )?;
                    }
                },
                Line::Rewind { name } => match session.rewind(&name) {
                    Ok(info) => {
                        kept_sources.clear();
                        fork_ids.clear();
                        emit(
                            &out,
                            &json!({
                                "event": "rewound",
                                "name": info.name,
                                "made": info.made,
                                "pending": info.pending,
                            }),
                        )?;
                    }
                    Err(error) => {
                        let cli = CliError::Sandbox(error);
                        emit(
                            &out,
                            &error_event(line_number, cli.code(), &cli.to_string()),
                        )?;
                    }
                },
                Line::Keep { command, writable } => {
                    let guest_cmd = GuestCommand {
                        argv: command.argv,
                        dir: command.dir,
                        env: command.env,
                        timeout: command.timeout,
                        interrupted: Some(flag.clone()),
                        output: None,
                    };
                    let kept = if writable {
                        session.keep_writable(guest_cmd)
                    } else {
                        session.keep(guest_cmd)
                    };
                    match kept {
                        Ok(KeepOutcome::Kept(source)) => {
                            let digest = source.digest.clone();
                            let memory = source.memory;
                            kept_sources.insert(digest.clone(), source);
                            emit(
                                &out,
                                &json!({
                                    "event": "kept",
                                    "digest": digest,
                                    "memory_bytes": memory,
                                    "writable": writable,
                                }),
                            )?;
                        }
                        Ok(KeepOutcome::Ended(_)) => {
                            emit(
                                &out,
                                &error_event(
                                    line_number,
                                    "usage",
                                    "command exited before reading standard input",
                                ),
                            )?;
                        }
                        Err(error @ poet_sandbox::Error::TierUnsupported { .. }) => {
                            let cli = CliError::Sandbox(error);
                            emit(
                                &out,
                                &error_event(line_number, cli.code(), &cli.to_string()),
                            )?;
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
                Line::Swarm {
                    source,
                    inputs,
                    timeout,
                    wave,
                } => {
                    let Some(kept) = kept_sources.get(&source).cloned() else {
                        let cli =
                            CliError::Sandbox(poet_sandbox::Error::ForkStale { digest: source });
                        emit(
                            &out,
                            &error_event(line_number, cli.code(), &cli.to_string()),
                        )?;
                        continue;
                    };
                    let cmds: Vec<CloneCommand> = inputs
                        .iter()
                        .map(|input| CloneCommand {
                            input: input.as_bytes().to_vec(),
                            timeout,
                            interrupted: Some(flag.clone()),
                            priority: ClonePriority::Utility,
                        })
                        .collect();
                    let run = match wave {
                        Some(wave) => session.swarm_paced(&kept, cmds, wave),
                        None => session.swarm(&kept, cmds),
                    };
                    match run {
                        Ok(results) => {
                            let (clones, _) = swarm_clones_json(&vm, &inputs, results)?;
                            emit(
                                &out,
                                &json!({
                                    "event": "swarm",
                                    "source_digest": source,
                                    "clones": clones,
                                }),
                            )?;
                        }
                        Err(
                            error @ (poet_sandbox::Error::ForkStale { .. }
                            | poet_sandbox::Error::ForkBudgetExceeded { .. }
                            | poet_sandbox::Error::TierUnsupported { .. }),
                        ) => {
                            let cli = CliError::Sandbox(error);
                            emit(
                                &out,
                                &error_event(line_number, cli.code(), &cli.to_string()),
                            )?;
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
                Line::Fork {
                    source,
                    call,
                    timeout,
                    priority,
                } => {
                    let Some(kept) = kept_sources.get(&source).cloned() else {
                        let cli =
                            CliError::Sandbox(poet_sandbox::Error::ForkStale { digest: source });
                        emit(
                            &out,
                            &error_event(line_number, cli.code(), &cli.to_string()),
                        )?;
                        continue;
                    };
                    match session.fork(
                        &kept,
                        ForkRequest {
                            call: call.as_bytes().to_vec(),
                            timeout,
                            priority,
                        },
                    ) {
                        Ok(id) => {
                            fork_ids.insert(id.number(), id);
                            emit(
                                &out,
                                &json!({
                                    "event": "forked",
                                    "fork": id.number(),
                                    "source_digest": source,
                                }),
                            )?;
                        }
                        Err(error) => {
                            let cli = CliError::Sandbox(error);
                            emit(
                                &out,
                                &error_event(line_number, cli.code(), &cli.to_string()),
                            )?;
                        }
                    }
                }
                Line::Adopt { fork, call } => {
                    let Some(id) = fork_ids.remove(&fork) else {
                        let cli = CliError::Sandbox(poet_sandbox::Error::ForkUnknown { fork });
                        emit(
                            &out,
                            &error_event(line_number, cli.code(), &cli.to_string()),
                        )?;
                        continue;
                    };
                    match session.adopt(id, call.as_bytes()) {
                        Ok(Adoption::Matched(end)) => {
                            let (outcome, usage, changeset, receipt, signature) =
                                clone_fields_json(&vm, &end)?;
                            emit(
                                &out,
                                &json!({
                                    "event": "adopted",
                                    "fork": fork,
                                    "matched": true,
                                    "reason": null,
                                    "outcome": outcome,
                                    "usage": usage,
                                    "changeset": changeset,
                                    "receipt": receipt,
                                    "signature": signature,
                                }),
                            )?;
                        }
                        Ok(Adoption::Missed(miss)) => {
                            emit(
                                &out,
                                &json!({
                                    "event": "adopted",
                                    "fork": fork,
                                    "matched": false,
                                    "reason": miss.as_str(),
                                    "outcome": null,
                                    "usage": null,
                                    "changeset": null,
                                    "receipt": null,
                                    "signature": null,
                                }),
                            )?;
                        }
                        Err(error) => {
                            let cli = CliError::Sandbox(error);
                            emit(
                                &out,
                                &error_event(line_number, cli.code(), &cli.to_string()),
                            )?;
                        }
                    }
                }
                Line::DiscardForks { forks } => {
                    let mut ids = Vec::with_capacity(forks.len());
                    let mut missing = None;
                    for num in &forks {
                        match fork_ids.get(num).copied() {
                            Some(id) => ids.push(id),
                            None => {
                                missing = Some(*num);
                                break;
                            }
                        }
                    }
                    if let Some(fork) = missing {
                        let cli = CliError::Sandbox(poet_sandbox::Error::ForkUnknown { fork });
                        emit(
                            &out,
                            &error_event(line_number, cli.code(), &cli.to_string()),
                        )?;
                        continue;
                    }
                    match session.discard(&ids) {
                        Ok(()) => {
                            for num in &forks {
                                fork_ids.remove(num);
                            }
                            emit(
                                &out,
                                &json!({
                                    "event": "forks_discarded",
                                    "forks": forks,
                                }),
                            )?;
                        }
                        Err(error) => {
                            let cli = CliError::Sandbox(error);
                            emit(
                                &out,
                                &error_event(line_number, cli.code(), &cli.to_string()),
                            )?;
                        }
                    }
                }
            }
        }
        let mut run = opened.finish()?;
        // Each path is written on its own: a refused one is named and the command exits 2.
        let refused = if args.apply {
            apply_run(&mut run)?
        } else {
            Vec::new()
        };
        let applied = args.apply && refused.is_empty();
        let kept_id = if args.keep || args.kept.is_some() {
            Some(run.keep()?.to_string())
        } else {
            None
        };
        let mut finished = document(None, &run, applied, &vm)?;
        finished["policy_line"] = json!(policy_line(&rules, &run.receipt.decisions));
        finished["kept"] = json!(kept_id);
        finished["event"] = json!("finished");
        emit(&out, &finished)?;
        Ok(Answer {
            exit: refusal_exit(&refused),
            text: String::new(),
            report: (!refused.is_empty()).then(|| refused_line(&refused)),
            json: Json::Null,
        })
    }
}

/// The policy line that would allow the hosts `decisions` refused, or `None` when they refused
/// none that a line can allow.
fn policy_line(rules: &poet_sandbox::EgressRules, decisions: &[Decision]) -> Option<String> {
    let refused = rules.refused_hosts(decisions);
    (!refused.is_empty()).then(|| rules.hosts_line(&refused))
}

fn stream_index(stream: Stream) -> usize {
    match stream {
        Stream::Stdout => 0,
        Stream::Stderr => 1,
    }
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

/// The changes as the report counts them, with those left out of the review.
fn changes(receipt: &Receipt) -> String {
    let changes = &receipt.changeset;
    let ignored = receipt.ignored;
    let left_out = ignored.added + ignored.changed + ignored.deleted;
    format!(
        "{} added, {} changed, {} deleted{}",
        changes.added.len(),
        changes.changed.len(),
        changes.deleted.len(),
        if left_out > 0 {
            format!(", {left_out} ignored and not applied")
        } else {
            String::new()
        }
    )
}

/// The `--json` document of a run, as `ampoule schema` describes it: the receipt in the receipt
/// crate's form, and its signature with the user's key.
fn document(
    outcome: Option<&poet_sandbox::GuestOutcome>,
    run: &poet_sandbox::Run,
    applied: bool,
    vm: &Vm,
) -> Result<Json, CliError> {
    let receipt = vm.receipt_json(&run.receipt)?;
    let signature = vm.sign(&receipt)?;
    let mut document = json!({
        "changeset": receipt["changeset"].clone(),
        "receipt": receipt,
        "signature": signature,
        "applied": applied,
        "usage": usage_json(&run.usage),
    });
    if let Some(outcome) = outcome {
        document["outcome"] = json!({
            "exit": poet_sandbox_receipt::exit_json(&outcome.exit),
            "stdout": String::from_utf8_lossy(&outcome.stdout),
            "stderr": String::from_utf8_lossy(&outcome.stderr),
            "truncated": outcome.truncated,
        });
    }
    Ok(document)
}

/// The world's usage in a run's `--json` document, with the names `native run` uses.
fn usage_json(usage: &poet_sandbox::Usage) -> Json {
    json!({
        "peak_memory_bytes": usage.peak_memory,
        "peak_footprint_bytes": usage.peak_footprint,
        "group_peak_memory_bytes": usage.group_peak_memory,
        "group_peak_footprint_bytes": usage.group_peak_footprint,
        "world_peak_memory_bytes": usage.world_peak_memory,
    })
}

/// The world's peak memory for the report on standard error: its footprint where the
/// system gives one, which counts what resident memory leaves out.
fn usage_text(usage: &poet_sandbox::Usage) -> String {
    match usage.peak_footprint.or(usage.peak_memory) {
        Some(bytes) => format!("world peak memory {:.1} MiB", bytes as f64 / 1048576.0),
        None => "world peak memory unknown".to_string(),
    }
}

/// What `vm shell` was given.
pub struct ShellArgs {
    /// The project folder.
    pub workspace: PathBuf,
    /// Whether to make the workspace of the folder when it has none.
    pub init: bool,
    /// The policy file, or `None` for the default policy.
    pub policy: Option<PathBuf>,
    /// Whether to apply the changes at the end.
    pub apply: bool,
    /// The program and its arguments; `sh` when empty.
    pub argv: Vec<OsString>,
}

/// The terminal in raw mode while this lives: keys go to the guest as they are typed, Ctrl-C too.
/// Dropping it puts the terminal back as it was.
struct RawMode {
    original: rustix::termios::Termios,
}

impl RawMode {
    fn enter() -> io::Result<RawMode> {
        let stdin = io::stdin();
        let original = rustix::termios::tcgetattr(&stdin)?;
        let mut raw = original.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &raw)?;
        Ok(RawMode { original })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = rustix::termios::tcsetattr(
            io::stdin(),
            rustix::termios::OptionalActions::Now,
            &self.original,
        );
    }
}

/// The size of the terminal on standard output, as rows and columns; 24 by 80 when it gives none.
fn window_size() -> (u16, u16) {
    match rustix::termios::tcgetwinsize(io::stdout()) {
        Ok(size) if size.ws_row > 0 && size.ws_col > 0 => (size.ws_row, size.ws_col),
        _ => (24, 80),
    }
}

/// How often the window's size is looked at while a shell runs.
const SIZE_POLL: Duration = Duration::from_millis(200);

/// Runs a program on a terminal in the VM sandbox, with the user's terminal attached:
/// keys and window sizes go to the guest, what it shows comes back. The changes and the receipt are
/// as for `vm run`.
pub fn shell(args: ShellArgs, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Err(CliError::Usage(
            "vm shell needs a terminal on standard input and output; for a script, use vm session"
                .to_string(),
        ));
    }
    let vm = here(interrupted.clone())?;
    let (source, file) = session_policy(&vm, &args.policy, &args.workspace)?;
    let mut prepared = prepare(&vm, &args.workspace, args.init, file, &source, vec![])?;
    prepared.use_terminal();
    let argv = if args.argv.is_empty() {
        vec![OsString::from("sh")]
    } else {
        args.argv.clone()
    };
    let term = std::env::var_os("TERM").unwrap_or_else(|| "xterm-256color".into());
    {
        let rules = prepared.request().rules.clone();
        let mut opened = vm.open(prepared)?;
        let session = opened.session();
        let (rows, cols) = window_size();
        let (events, receiver) = std::sync::mpsc::channel();
        let command = GuestCommand {
            argv,
            env: vec![("TERM".into(), term)],
            output: Some(OutputSink::new(|_, data| {
                let mut out = io::stdout().lock();
                let _ = out.write_all(data);
                let _ = out.flush();
            })),
            ..GuestCommand::default()
        };
        let done = Arc::new(AtomicBool::new(false));
        let raw =
            RawMode::enter().map_err(|e| CliError::Data(poet_sandbox_data::DataError::Io(e)))?;
        {
            // Keys as they are typed. The thread ends with the process: a read of standard input
            // cannot be called off.
            let events = events.clone();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 1024];
                loop {
                    match io::stdin().lock().read(&mut buffer) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            if events
                                .send(poet_sandbox::TerminalEvent::Input(buffer[..n].to_vec()))
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                }
            });
        }
        let sizes = {
            let (events, done) = (events.clone(), done.clone());
            std::thread::spawn(move || {
                let mut last = (rows, cols);
                while !done.load(Ordering::SeqCst) {
                    std::thread::sleep(SIZE_POLL);
                    let now = window_size();
                    if now != last {
                        last = now;
                        let resize = poet_sandbox::TerminalEvent::Resize {
                            rows: now.0,
                            cols: now.1,
                        };
                        if events.send(resize).is_err() {
                            return;
                        }
                    }
                }
            })
        };
        drop(events);
        let outcome = session.terminal(command, rows, cols, receiver);
        done.store(true, Ordering::SeqCst);
        let _ = sizes.join();
        drop(raw);
        let outcome = outcome?;
        let mut run = opened.finish()?;
        // Each path is written on its own: a refused one is named and the command exits 2.
        let refused = if args.apply {
            apply_run(&mut run)?
        } else {
            Vec::new()
        };
        let applied = args.apply && refused.is_empty();
        let line = policy_line(&rules, &run.receipt.decisions);
        let mut report = format!(
            "\nampoule: {}; changes: {}; {}; {}\n",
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
                "ampoule: requests to hosts the policy does not allow were refused; to allow them, put this line in the policy: {line}\n"
            ));
        }
        report.push_str(&refused_line(&refused));
        let mut json = document(Some(&outcome), &run, applied, &vm)?;
        json["policy_line"] = json!(line);
        Ok(Answer {
            exit: refusal_exit(&refused),
            text: String::new(),
            report: Some(report),
            json,
        })
    }
}

/// The project folder `dir`, or the current folder, made absolute.
pub(crate) fn project_dir(dir: Option<PathBuf>) -> Result<PathBuf, CliError> {
    let dir = match dir {
        Some(dir) => dir,
        None => std::env::current_dir()
            .map_err(|error| CliError::Data(poet_sandbox_data::DataError::Io(error)))?,
    };
    fs::canonicalize(&dir)
        .map_err(|error| CliError::Usage(format!("{} cannot be used ({error})", dir.display())))
}

/// `ampoule policy init`: writes the default policy, with a comment
/// on each field, the project's toolchains (locked on first use), and its registry and git hosts and a git token
/// proposed but commented out, as the workspace's policy. Refused when one is there.
pub fn policy_init(dir: Option<PathBuf>, init: bool) -> Result<Answer, CliError> {
    let source = project_dir(dir)?;
    let locations = poet_sandbox_data::Locations::here()?;
    let workspace = workspace(&locations, &source, init)?;
    let path = locations.policy_file(&workspace)?;
    let proposal = poet_sandbox_vm::init_policy(&path, &source)?;
    let text = format!("{}\n", path.display());
    for d in &proposal.toolchains {
        let how = if d.pinned { ", which pins it" } else { "" };
        eprintln!("ampoule: {} (from {}{how})", d.reference(), d.file);
    }
    let remote = proposal.git_remote.as_ref();
    for h in &proposal.hosts {
        eprintln!(
            "ampoule: proposed host {} ({})",
            h.host.as_str(),
            h.note(remote)
        );
    }
    if let Some(port) = remote.and_then(|r| r.port_not_carried) {
        eprintln!("ampoule: the git remote is on port {port}, which the relay does not carry");
    }
    if let Some(url) = remote.and_then(|r| r.https_url.as_deref()) {
        eprintln!("ampoule: the git remote is not carried by the relay; in the guest use {url}");
    }
    if !proposal.hosts.is_empty() {
        eprintln!(
            "ampoule: the proposed hosts are not allowed: remove the # of `hosts` in {} to allow them",
            path.display()
        );
    }
    for g in &proposal.grants {
        eprintln!(
            "ampoule: proposed read-only folder {} at {} (path dependency {})",
            g.host.display(),
            g.guest,
            g.dependency.escape_debug()
        );
    }
    for host in &proposal.grants_left_out {
        eprintln!(
            "ampoule: no folder is proposed for {}: its place in the guest is not allowed or is taken",
            host.display().to_string().escape_debug()
        );
    }
    if !proposal.grants.is_empty() {
        eprintln!(
            "ampoule: the proposed folders are not granted: remove the # of a `[[grants]]` block in {} to grant it",
            path.display()
        );
    }
    Ok(Answer {
        exit: 0,
        text,
        report: None,
        json: json!({
            "path": path.display().to_string(),
            "exists": true,
            "toolchains": proposal.toolchains.iter().map(|d| json!({
                "toolchain": d.reference(),
                "file": d.file,
                "pinned": d.pinned,
            })).collect::<Vec<_>>(),
            "hosts": proposal.hosts.iter().map(|h| json!({
                "host": h.host.as_str(),
                "reason": match &h.reason {
                    poet_sandbox_vm::HostReason::Registry { .. } => "registry",
                    poet_sandbox_vm::HostReason::GitRemote => "git_remote",
                },
                "tool": match &h.reason {
                    poet_sandbox_vm::HostReason::Registry { tool, .. } => Some(tool.as_str()),
                    poet_sandbox_vm::HostReason::GitRemote => None,
                },
                "file": match &h.reason {
                    poet_sandbox_vm::HostReason::Registry { file, .. } => Some(file.as_str()),
                    poet_sandbox_vm::HostReason::GitRemote => None,
                },
            })).collect::<Vec<_>>(),
            "secrets": proposal.secrets.iter().map(|s| json!({
                "name": s.name,
                "hosts": s.hosts.iter().map(|h| h.as_str()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "grants": proposal.grants.iter().map(|g| json!({
                "host": g.host.display().to_string(),
                "guest": g.guest,
                "dependency": g.dependency,
            })).collect::<Vec<_>>(),
            "grants_left_out": proposal.grants_left_out.iter()
                .map(|h| h.display().to_string()).collect::<Vec<_>>(),
            "git_remote": remote.map(|r| json!({
                "name": r.name,
                "transport": r.transport.name(),
                "host": r.host.as_ref().map(|h| h.as_str()),
                "https_url": r.https_url,
                "port_not_carried": r.port_not_carried,
            })),
        }),
    })
}

/// `ampoule policy path`: where the workspace's policy is, and whether it is there.
pub fn policy_path(dir: Option<PathBuf>) -> Result<Answer, CliError> {
    let source = project_dir(dir)?;
    let locations = poet_sandbox_data::Locations::here()?;
    let workspace = locations.workspace_of(&source)?;
    let path = locations.policy_file(&workspace)?;
    let exists = path.is_file();
    Ok(Answer {
        exit: 0,
        text: format!("{}\n", path.display()),
        report: None,
        json: json!({ "path": path.display().to_string(), "exists": exists }),
    })
}

#[cfg(test)]
mod apply_tests {
    use super::*;

    #[test]
    fn a_world_peak_the_system_did_not_give_is_unknown_and_null() {
        let usage = poet_sandbox::Usage::default();
        assert_eq!(usage_text(&usage), "world peak memory unknown");
        assert!(usage_json(&usage)["peak_memory_bytes"].is_null());
        assert!(usage_json(&usage)["world_peak_memory_bytes"].is_null());
        let given = poet_sandbox::Usage {
            peak_memory: Some(3 << 20),
            ..usage
        };
        assert_eq!(usage_text(&given), "world peak memory 3.0 MiB");
    }

    #[test]
    fn a_refused_path_makes_the_command_exit_two_and_is_named() {
        let refused = vec!["README.md (workspace_changed)".to_string()];
        assert_eq!(refusal_exit(&refused), 2);
        assert_eq!(refusal_exit(&[]), 0);
        assert_eq!(
            refused_line(&refused),
            "ampoule: left out of the project, refused: README.md (workspace_changed)\n"
        );
        assert_eq!(refused_line(&[]), "");
    }
}

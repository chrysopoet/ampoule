//! `poet-sandbox vm run`, `vm session`, `vm shell`, `run`, `session run`, `swarm`, `fork`, and
//! `policy`: runs commands in the VM sandbox over a copy of a project. The command reads the
//! policy, finds or makes the project's workspace, asking on a terminal, and prints; the
//! composition is `poet-sandbox-vm`'s, and the rules are in the libraries (`poet-sandbox`,
//! `poet-sandbox-policy`, `poet-sandbox-data`).

mod branch;
mod policy;
mod run;
mod session;
mod shell;

use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use poet_sandbox::{Decision, GuestExit, OutputSink, Receipt, Stream};
use poet_sandbox_data::Workspace;
use poet_sandbox_policy::{parse, PolicyFile, Source};
use poet_sandbox_vm::{Event, Prepared, Vm};
use serde_json::{json, Value as Json};

use crate::error::CliError;

pub use branch::{fork_cmd, swarm_cmd};
pub use policy::{policy_init, policy_path};
pub use run::{quick_run, run, Args, QuickRunArgs};
pub use session::{session, session_run, SessionArgs};
pub use shell::{shell, ShellArgs};

/// When set to `1`, the session is treated as a terminal, so tests can answer workspace prompts
/// through a pipe. For tests only.
const ASSUME_TERMINAL: &str = "POET_SANDBOX_ASSUME_TERMINAL";

/// How long the install world gives one pack's installer.
const INSTALL_TIME_LIMIT: Duration = Duration::from_secs(30 * 60);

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

pub(super) struct PreparedZeroConfig {
    pub vm: Vm,
    pub project: PathBuf,
    pub guest_dir: Option<String>,
    pub prepared: Prepared,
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
                    "--seed '{text}' is not PATH=DIGEST; `poet-sandbox seed list` shows the digests"
                ))
            })?;
            if !poet_sandbox::is_seed_path(path) {
                return Err(CliError::Usage(format!(
                    "--seed '{text}': the path must be relative to the project, with no `..`"
                )));
            }
            if !poet_sandbox::is_sha256(digest) {
                return Err(CliError::Usage(format!(
                    "--seed '{text}': the digest must be 64 lowercase hex digits, as `poet-sandbox seed list` shows"
                )));
            }
            Ok((path.to_string(), digest.to_string()))
        })
        .collect()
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
                    "--secret '{text}' must be NAME=HOST[,HOST...]; store the value with `poet-sandbox secret set NAME`"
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

/// The text of the policy file at `path`.
pub(super) fn read_policy(path: &Path) -> Result<String, CliError> {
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
        "poet-sandbox: no policy given: the default, the workspace alone with no host",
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
pub(super) fn run_policy(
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
pub(super) fn session_policy(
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

/// Whether the user can be asked a question: standard input and standard error are both a terminal.
pub(crate) fn interactive() -> bool {
    std::env::var_os(ASSUME_TERMINAL).is_some_and(|value| value == "1")
        || (io::stdin().is_terminal() && io::stderr().is_terminal())
}

/// The workspace of the project. With `--init`, the workspace proposal is made when there
/// is none; on a terminal, workspace questions are asked first; otherwise a folder with none is
/// refused. What was made is said on standard error.
pub(super) fn workspace(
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

pub(super) fn say_created(workspace: &Workspace) {
    let _ = writeln!(
        io::stderr(),
        "poet-sandbox: created workspace '{}' for {}",
        workspace.name,
        workspace.dir.display()
    );
}

/// Shows a step of the preparation on standard error.
pub(super) fn progress(event: Event<'_>) {
    let _ = match event {
        Event::Pack(line) => writeln!(io::stderr(), "poet-sandbox: {line}"),
    };
}

/// Checks the policy's packs, finds or makes the workspace of `dir` (asking on a terminal), then lets
/// `poet-sandbox-vm` prepare the rest, with the seeds `seeds`, which the session checks as it opens.
/// A pack that cannot be named is refused before a workspace is made.
pub(super) fn prepare(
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

/// A sink that writes a command's output to poet-sandbox's own streams as it comes.
pub(super) fn passthrough() -> OutputSink {
    OutputSink::new(|stream, data| {
        let _ = match stream {
            Stream::Stdout => io::stdout().lock().write_all(data),
            Stream::Stderr => io::stderr().lock().write_all(data),
        };
    })
}

/// The VM sandbox as the command composes it: this user's, with `poet-sandbox-install`'s install
/// world on its own VM sandbox, so a pack the machine does not keep is built by its installer.
pub fn here(interrupted: Arc<AtomicBool>) -> Result<Vm, CliError> {
    let world = poet_sandbox_install::VmInstallWorld::new(
        Vm::here(interrupted.clone())?,
        INSTALL_TIME_LIMIT,
    );
    Ok(Vm::here(interrupted)?.with_install_world(Box::new(world)))
}

/// Computes the guest working directory when a zero-config run starts from a subdirectory of the
/// project's Git root.
pub(super) fn guest_subdir(root: &Path, start: &Path) -> Option<String> {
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

pub(super) fn prepare_zero_config(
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
            "poet-sandbox: auto-detected toolchains: {}",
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

/// Applies a run's reviewed changes to the project, a path at a time. The paths that were
/// refused are returned as `path (code)`, and the caller says so and exits 2.
pub(super) fn apply_run(run: &mut poet_sandbox::Run) -> Result<Vec<String>, CliError> {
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
pub(super) fn refused_line(refused: &[String]) -> String {
    if refused.is_empty() {
        String::new()
    } else {
        format!(
            "poet-sandbox: left out of the project, refused: {}\n",
            refused.join(", ")
        )
    }
}

/// The exit code of a command whose apply refused a path: 2, or 0 when none was refused.
pub(super) fn refusal_exit(refused: &[String]) -> u8 {
    if refused.is_empty() {
        0
    } else {
        2
    }
}

/// The policy line that would allow the hosts `decisions` refused, or `None` when they refused
/// none that a line can allow.
pub(super) fn policy_line(
    rules: &poet_sandbox::EgressRules,
    decisions: &[Decision],
) -> Option<String> {
    let refused = rules.refused_hosts(decisions);
    (!refused.is_empty()).then(|| rules.hosts_line(&refused))
}

/// How a command ended, for people.
pub(super) fn ended(exit: &GuestExit) -> String {
    match exit {
        GuestExit::Code(code) => format!("exit code {code}"),
        GuestExit::Signal(signal) => format!("killed by signal {signal}"),
        GuestExit::NotStarted(_) => "not started".to_string(),
        GuestExit::TimedOut => "stopped at its time limit".to_string(),
        GuestExit::Interrupted => "interrupted".to_string(),
    }
}

/// The changes as the report counts them, with those left out of the review.
pub(super) fn changes(receipt: &Receipt) -> String {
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

/// The `--json` document of a run, as `poet-sandbox schema` describes it: the receipt in the
/// receipt crate's form, and its signature with the user's key.
pub(super) fn document(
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
pub(super) fn usage_json(usage: &poet_sandbox::Usage) -> Json {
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
pub(super) fn usage_text(usage: &poet_sandbox::Usage) -> String {
    match usage.peak_footprint.or(usage.peak_memory) {
        Some(bytes) => format!("world peak memory {:.1} MiB", bytes as f64 / 1048576.0),
        None => "world peak memory unknown".to_string(),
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
            "poet-sandbox: left out of the project, refused: README.md (workspace_changed)\n"
        );
        assert_eq!(refused_line(&[]), "");
    }
}

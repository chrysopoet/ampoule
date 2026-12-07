//! `ampoule vm run` and `ampoule vm session` (ADR 0009, ADR 0021, ADR 0024): run commands in the VM
//! sandbox over a copy of a project. The command finds the project's workspace, reads the policy,
//! and composes the adapters; the rules are in the libraries (`ampoule-sandbox`, `ampoule-policy`,
//! `ampoule-data`).

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ampoule_data::Workspace;
use ampoule_policy::{parse, Context, Policy, PolicyFile, Source};
use ampoule_sandbox::{
    Decision, Error as SandboxError, GuestCommand, GuestExit, OutputSink, Receipt, Request, Stream,
};
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;
use crate::session::{output_event, parse_line, refused_event, Utf8Pieces};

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

/// The text of the policy file at `path`.
fn read_policy(path: &Path) -> Result<String, CliError> {
    fs::read_to_string(path).map_err(|error| {
        CliError::Usage(format!(
            "the policy {} cannot be read ({error})",
            path.display()
        ))
    })
}

/// The default policy (ADR 0026), said on standard error so the user knows what the run was given.
fn default_policy() -> Result<PolicyFile, CliError> {
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let file = ampoule_policy::default_file(std::env::consts::ARCH, processors)?;
    let _ = writeln!(
        io::stderr(),
        "ampoule: no policy given: the default, the workspace alone with no host, on the base image {}",
        &file.image_digest[..12]
    );
    Ok(file)
}

/// The workspace's policy file for the project in `dir`, when the folder has a workspace (ADR 0055).
/// Nothing is made: a folder with no workspace has no workspace policy.
fn workspace_policy(dir: &Path) -> Option<PathBuf> {
    let locations = ampoule_data::Locations::here().ok()?;
    let source = fs::canonicalize(dir).ok()?;
    let workspace = locations.workspace_of(&source).ok()?;
    locations.policy_file(&workspace).ok()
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

/// The policy of `vm run` (ADR 0055): the file; with none, standard input when it is not a
/// terminal; then the workspace's policy; then the default (ADR 0026).
fn run_policy(path: &Option<PathBuf>, dir: &Path) -> Result<(Source, PolicyFile), CliError> {
    let source = Source::find(
        path.as_deref(),
        !stdin_is_terminal(),
        workspace_policy(dir).as_deref(),
    );
    let file = read_source(&source)?;
    Ok((source, file))
}

/// The policy of `vm session` and `vm shell` (ADR 0055): the file, the workspace's policy, or the
/// default; standard input carries the commands or the terminal.
fn session_policy(path: &Option<PathBuf>, dir: &Path) -> Result<(Source, PolicyFile), CliError> {
    let source = Source::find(path.as_deref(), false, workspace_policy(dir).as_deref());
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

/// The workspace of the project (ADR 0023). With `--init`, workroom's proposal is made when there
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

/// What a run and a sandbox session both start from: the project, its policy and workspace, and
/// the image and runner the policy needs.
struct Prepared {
    source: PathBuf,
    policy: Policy,
    image: PathBuf,
    runner: PathBuf,
    locations: ampoule_data::Locations,
    workspace: Workspace,
    toolchains: Vec<ampoule_sandbox::PackMount>,
    pack_check: ampoule_toolchain::PackCheck,
}

/// The catalog's packs for a policy's `toolchains` (ADR 0030), found before anything is made, so a
/// pack the catalog does not have stops the request at once.
fn catalog_packs(
    file: &PolicyFile,
    lock: Option<PathBuf>,
) -> Result<Vec<ampoule_toolchain::Pack>, CliError> {
    let refs = ampoule_policy::toolchains_of(&file.toolchains)?;
    if refs.is_empty() {
        return Ok(vec![]);
    }
    // The shipped catalog, and the lock beside the policy file (ADR 0042). A policy read from
    // standard input or the default has no file, and so no lock.
    let shipped = ampoule_toolchain::Catalog::builtin()?;
    let catalog = match lock {
        Some(path) => shipped.with_lock(&ampoule_toolchain::read_lock(&path)?)?,
        None => shipped,
    };
    let arch = std::env::consts::ARCH;
    Ok(refs
        .iter()
        .map(|reference| catalog.find(reference, arch).cloned())
        .collect::<Result<_, _>>()?)
}

/// Each pack fetched, if this machine does not have it yet; the check of the packs runs beside the
/// boot, and is waited for before the first command (ADR 0030).
fn ensure_packs(
    locations: &ampoule_data::Locations,
    packs: &[ampoule_toolchain::Pack],
) -> Result<
    (
        Vec<ampoule_sandbox::PackMount>,
        ampoule_toolchain::PackCheck,
    ),
    CliError,
> {
    let store = ampoule_toolchain::Store::new(locations.toolchains_dir());
    let download = ampoule_download::HttpDownload::new();
    let say = |line: &str| {
        let _ = writeln!(io::stderr(), "ampoule: {line}");
    };
    let mounts = packs
        .iter()
        .map(|pack| {
            let image = store.fetch_missing(pack, &download, &ampoule_erofs::ErofsWriter, &say)?;
            Ok(ampoule_sandbox::PackMount {
                tool: pack.tool.clone(),
                version: pack.version.clone(),
                digest: pack.tree.clone(),
                image: image.path,
                image_digest: image.digest,
                resolved: pack.resolved,
            })
        })
        .collect::<Result<Vec<_>, CliError>>()?;
    let check = store.check_in_background(packs);
    Ok((mounts, check))
}

/// Fetches the base image this build pins, when the policy names it and this machine does not have
/// it (ADR 0032): its archive from the lock's URL, checked against the lock's SHA-256, unpacked, and
/// its tree checked against its digest, through the same mechanism as a toolchain pack. Another
/// image is not fetched: the caller then reports it missing.
fn fetch_image(image: &Path, digest: &str) -> Result<(), CliError> {
    let Some(asset) = ampoule_policy::base_image_asset(std::env::consts::ARCH) else {
        return Ok(());
    };
    if asset.digest != digest {
        return Ok(());
    }
    let say = |line: &str| {
        let _ = writeln!(io::stderr(), "ampoule: fetching the guest image, {line}");
    };
    let part = ampoule_toolchain::Part {
        layout: ampoule_toolchain::Layout::Root,
        url: asset.url.clone(),
        sha256: asset.sha256.clone(),
    };
    ampoule_toolchain::fetch_into(
        &[part],
        &[],
        digest,
        image,
        &ampoule_download::HttpDownload::new(),
        &|_| Ok(()),
        &say,
    )
    .map_err(|error| match error {
        ampoule_toolchain::ToolchainError::Mismatch {
            expected, found, ..
        } => CliError::Sandbox(SandboxError::ImageMismatch { expected, found }),
        other => CliError::Sandbox(SandboxError::SandboxUnavailable {
            missing: format!(
                "the guest image {}: it could not be fetched ({other}); build it with image/build",
                image.display()
            ),
            source: io::Error::other(other.code()),
        }),
    })
}

/// Finds the project, checks the policy `file`, finds or makes the workspace, and checks that the
/// image and the runner are there. The policy is read before this, so a request that fails at once
/// makes no workspace.
fn prepare(
    dir: &Path,
    init: bool,
    file: PolicyFile,
    source: &Source,
) -> Result<Prepared, CliError> {
    let packs = catalog_packs(&file, source.lock())?;
    let source = fs::canonicalize(dir)
        .map_err(|error| CliError::Usage(format!("{} cannot be used ({error})", dir.display())))?;
    let locations = ampoule_data::Locations::here()?;
    let workspace = workspace(&locations, &source, init)?;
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
        fetch_image(&image, &policy.image_digest)?;
    }
    if !image.is_dir() {
        return Err(SandboxError::SandboxUnavailable {
            missing: format!("the guest image {} (run image/build)", image.display()),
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
    // Packs are fetched last, so a request that fails for another reason downloads nothing.
    let (toolchains, pack_check) = ensure_packs(&locations, &packs)?;
    Ok(Prepared {
        source,
        policy,
        image,
        runner,
        locations,
        workspace,
        toolchains,
        pack_check,
    })
}

/// Composes the adapters, holds the workspace, reads the receipt key, and calls `body` with the
/// sandbox, the request and the key. The key is read, or made, first, so a key that cannot be used
/// costs no run.
fn with_sandbox<T>(
    prepared: Prepared,
    interrupted: Arc<AtomicBool>,
    body: impl FnOnce(
        &ampoule_sandbox::Sandbox,
        &ampoule_clone::DiskKept,
        Request,
        &ampoule_receipt::ReceiptKey,
        ampoule_toolchain::PackCheck,
    ) -> Result<T, CliError>,
) -> Result<T, CliError> {
    use ampoule_clone::DiskCloner;
    use ampoule_krun::KrunMachine;
    use ampoule_process::System;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::Sandbox;

    let Prepared {
        source,
        policy,
        image,
        runner,
        locations,
        workspace,
        toolchains,
        pack_check,
    } = prepared;
    // The run holds the workspace until it ends, so rename and delete are refused meanwhile.
    let _hold = locations.hold(&workspace)?;
    let cloner = DiskCloner::new(locations.copies_dir(&workspace)?).with_kept(locations.kept_dir());
    let kept = ampoule_clone::DiskKept::new(locations.kept_dir());
    let folder = std::env::temp_dir();
    let egress = RelayEgress::new(folder.join("ampoule-relays"));
    let machine =
        KrunMachine::new(Box::new(System::new(interrupted)), runner).with_socket_folder(folder);
    // A read-only grant of many small files is given as a disk (ADR 0044), written in a folder of the
    // workspace that only the user can read, and removed as the run ends.
    let writer = ampoule_erofs::ErofsWriter;
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::StampedImages,
        ampoule_agent::BUILD,
    )
    .with_disks(&writer, locations.disks_dir(&workspace)?);
    let request = Request {
        source,
        image,
        image_digest: policy.image_digest,
        grants: policy.grants,
        rules: policy.rules,
        memory_mib: policy.memory_mib,
        cpus: policy.cpus,
        review: policy.review,
        toolchains,
        ports: policy.ports,
        proxy_port: policy.proxy_port,
        sockets: policy.sockets,
    };
    let key = ampoule_receipt::ReceiptKey::load_or_create(&locations.receipt_key_file())?;
    body(&sandbox, &kept, request, &key, pack_check)
}

/// A sink that writes a command's output to ampoule's own streams as it comes (ADR 0024).
fn passthrough() -> OutputSink {
    OutputSink::new(|stream, data| {
        let _ = match stream {
            Stream::Stdout => io::stdout().lock().write_all(data),
            Stream::Stderr => io::stderr().lock().write_all(data),
        };
    })
}

/// Runs the command. `interrupted` is the flag Ctrl-C sets.
pub fn run(args: Args, interrupted: Arc<AtomicBool>, as_json: bool) -> Result<Answer, CliError> {
    let (source, file) = run_policy(&args.policy, &args.workspace)?;
    let prepared = prepare(&args.workspace, args.init, file, &source)?;
    let policy_source = source.name();
    let command = GuestCommand {
        argv: args.argv,
        timeout: args.timeout,
        interrupted: Some(interrupted.clone()),
        // Without --json, the command's output is ours, as it comes; with it, the document holds it.
        output: (!as_json).then(passthrough),
        ..GuestCommand::default()
    };
    with_sandbox(
        prepared,
        interrupted,
        |sandbox, _kept, request, key, pack_check| {
            let rules = request.rules.clone();
            // The packs are checked while the guest boots, and before the command runs: a session
            // dropped on a failed check is discarded.
            let mut session = sandbox.open(request)?;
            pack_check.wait()?;
            let outcome = session.exec(command)?;
            let mut run = session.finish()?;
            run.receipt.policy = Some(policy_source.to_string());
            if matches!(outcome.exit, GuestExit::Interrupted) {
                // Ctrl-C: the copy is discarded when the run is dropped, and the command ends as
                // ampoule's interruption (exit 130), as `ampoule run` does.
                return Err(CliError::Ampoule(ampoule::Error::Interrupted));
            }
            let applied = if args.apply {
                run.apply()?;
                true
            } else {
                false
            };
            // Without --apply the copy is dropped at the end, which discards it.
            let line = policy_line(&rules, &run.receipt.decisions);
            let mut report = format!(
                "ampoule: {}; changes: {}; {}; {}\n",
                ended(&outcome.exit),
                changes(&run.receipt),
                if applied {
                    "applied to the project"
                } else {
                    "not applied"
                },
                usage_text(&run.usage)
            );
            if let Some(line) = &line {
                report.push_str(&format!(
                "ampoule: requests to hosts the policy does not allow were refused; to allow them, put this line in the policy: {line}\n"
            ));
            }
            let mut json = document(Some(&outcome), &run, applied, key)?;
            json["policy_line"] = json!(line);
            Ok(Answer {
                // The output was written as it came.
                text: String::new(),
                report: Some(report),
                json,
            })
        },
    )
}

/// What `vm session` was given.
pub struct SessionArgs {
    /// The project folder.
    pub workspace: PathBuf,
    /// Whether to make the workspace of the folder when it has none.
    pub init: bool,
    /// The policy file, or `None` for the default policy.
    pub policy: Option<PathBuf>,
    /// Whether to apply the changes at the end.
    pub apply: bool,
    /// Whether to keep the copy at the end (ADR 0053).
    pub keep: bool,
    /// The kept copy to open on, in place of a new copy.
    pub kept: Option<String>,
    /// Whether each command takes in the parent's changes and publishes its own (ADR 0053).
    pub sync: bool,
}

/// Writes one event as one line of standard output.
fn emit(out: &Mutex<io::Stdout>, event: &Json) -> Result<(), CliError> {
    let mut out = out.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    writeln!(out, "{event}")
        .and_then(|()| out.flush())
        .map_err(|error| CliError::Data(ampoule_data::DataError::Io(error)))
}

/// How often the sandbox session looks at Ctrl-C while it waits for the next line.
const LINE_POLL: Duration = Duration::from_millis(50);

/// Runs a sandbox session (ADR 0024): one command per line of standard input, one event per line of
/// standard output, and the run's document at the end of input. Everything is written as it comes;
/// the answer is empty.
pub fn session(args: SessionArgs, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    let (source, file) = session_policy(&args.policy, &args.workspace)?;
    let prepared = prepare(&args.workspace, args.init, file, &source)?;
    let policy_source = source.name();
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
    with_sandbox(
        prepared,
        interrupted,
        move |sandbox, kept, mut request, key, pack_check| {
            use ampoule_sandbox::KeptCopies;
            let rules = request.rules.clone();
            let mut session = match &args.kept {
                Some(id) => {
                    let id = ampoule_sandbox::KeptId::parse(id).ok_or_else(|| {
                        CliError::Usage(format!(
                            "'{id}' is not a kept copy's id; `ampoule kept list` shows them"
                        ))
                    })?;
                    let info = kept.list()?.into_iter().find(|info| info.id == id);
                    let info = info.ok_or_else(|| ampoule_sandbox::Error::KeptCopyUnknown {
                        id: id.to_string(),
                    })?;
                    // A fork's source is its parent's copy, which the request names in its place.
                    if info.parent.is_some() {
                        request.source = info.source.clone();
                    }
                    sandbox.open_kept(kept, &id, request, args.sync)?
                }
                None => sandbox.open(request)?,
            };
            pack_check.wait()?;
            let mut number = 0usize;
            let mut line_number = 0usize;
            loop {
                if flag.load(Ordering::SeqCst) {
                    // The session is dropped, which discards it.
                    return Err(CliError::Ampoule(ampoule::Error::Interrupted));
                }
                let line = match incoming.recv_timeout(LINE_POLL) {
                    Ok(line) => line.map_err(|error| {
                        CliError::Usage(format!("standard input cannot be read ({error})"))
                    })?,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                };
                line_number += 1;
                if line.trim().is_empty() {
                    continue;
                }
                let line = match parse_line(&line) {
                    Ok(line) => line,
                    Err(message) => {
                        emit(&out, &refused_event(line_number, &message))?;
                        continue;
                    }
                };
                let pieces = Arc::new(Mutex::new([Utf8Pieces::default(), Utf8Pieces::default()]));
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
                    return Err(CliError::Ampoule(ampoule::Error::Interrupted));
                }
                for stream in [Stream::Stdout, Stream::Stderr] {
                    let rest = pieces.lock().unwrap_or_else(|p| p.into_inner())
                        [stream_index(stream)]
                    .finish();
                    if !rest.is_empty() {
                        emit(&out, &output_event(number, stream, &rest))?;
                    }
                }
                let mut exited = json!({
                    "event": "exited",
                    "command": number,
                    "exit": ampoule_receipt::exit_json(&outcome.exit),
                    "truncated": outcome.truncated,
                    "policy_line": line,
                });
                if let Some(sync) = &outcome.sync {
                    exited["sync"] = json!({
                        "taken": ampoule_receipt::changeset_json(&sync.taken),
                        "published": ampoule_receipt::changeset_json(&sync.published),
                        "conflicts": sync.conflicts.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
                    });
                }
                emit(&out, &exited)?;
                number += 1;
            }
            let mut run = session.finish()?;
            run.receipt.policy = Some(policy_source.to_string());
            let applied = if args.apply {
                run.apply()?;
                true
            } else {
                false
            };
            let kept_id = if args.keep || args.kept.is_some() {
                Some(run.keep()?.to_string())
            } else {
                None
            };
            let mut finished = document(None, &run, applied, key)?;
            finished["policy_line"] = json!(policy_line(&rules, &run.receipt.decisions));
            finished["kept"] = json!(kept_id);
            finished["event"] = json!("finished");
            emit(&out, &finished)?;
            Ok(Answer {
                text: String::new(),
                report: None,
                json: Json::Null,
            })
        },
    )
}

/// The policy line that would allow the hosts `decisions` refused, or `None` when they refused
/// none that a line can allow (ADR 0028).
fn policy_line(rules: &ampoule_sandbox::EgressRules, decisions: &[Decision]) -> Option<String> {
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

/// The changes as the report counts them, with those left out of the review (ADR 0025).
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
/// crate's form, and its signature with the user's key (ADR 0019).
fn document(
    outcome: Option<&ampoule_sandbox::GuestOutcome>,
    run: &ampoule_sandbox::Run,
    applied: bool,
    key: &ampoule_receipt::ReceiptKey,
) -> Result<Json, CliError> {
    let receipt = ampoule_receipt::receipt_json(&run.receipt);
    let signature = key.sign(&receipt)?;
    let mut document = json!({
        "changeset": receipt["changeset"].clone(),
        "receipt": receipt,
        "signature": signature,
        "applied": applied,
        "usage": usage_json(&run.usage),
    });
    if let Some(outcome) = outcome {
        document["outcome"] = json!({
            "exit": ampoule_receipt::exit_json(&outcome.exit),
            "stdout": String::from_utf8_lossy(&outcome.stdout),
            "stderr": String::from_utf8_lossy(&outcome.stderr),
            "truncated": outcome.truncated,
        });
    }
    Ok(document)
}

/// The world's usage in a run's `--json` document (ADR 0040), with the names `native run` uses.
fn usage_json(usage: &ampoule_sandbox::Usage) -> Json {
    json!({
        "peak_memory_bytes": usage.peak_memory,
        "peak_footprint_bytes": usage.peak_footprint,
        "group_peak_memory_bytes": usage.group_peak_memory,
        "group_peak_footprint_bytes": usage.group_peak_footprint,
    })
}

/// The world's peak memory for the report on standard error (ADR 0040): its footprint where the
/// system gives one, which counts what resident memory leaves out.
fn usage_text(usage: &ampoule_sandbox::Usage) -> String {
    let bytes = usage.peak_footprint.unwrap_or(usage.peak_memory);
    format!("world peak memory {:.1} MiB", bytes as f64 / 1048576.0)
}

/// What `vm shell` was given (ADR 0033).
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

/// Runs a program on a terminal in the VM sandbox (ADR 0033), with the user's terminal attached:
/// keys and window sizes go to the guest, what it shows comes back. The changes and the receipt are
/// as for `vm run`.
pub fn shell(args: ShellArgs, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Err(CliError::Usage(
            "vm shell needs a terminal on standard input and output; for a script, use vm session"
                .to_string(),
        ));
    }
    let (source, file) = session_policy(&args.policy, &args.workspace)?;
    let prepared = prepare(&args.workspace, args.init, file, &source)?;
    let policy_source = source.name();
    let argv = if args.argv.is_empty() {
        vec![OsString::from("sh")]
    } else {
        args.argv.clone()
    };
    let term = std::env::var_os("TERM").unwrap_or_else(|| "xterm-256color".into());
    with_sandbox(
        prepared,
        interrupted,
        |sandbox, _kept, request, key, pack_check| {
            let rules = request.rules.clone();
            let mut session = sandbox.open(request)?;
            pack_check.wait()?;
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
                RawMode::enter().map_err(|e| CliError::Data(ampoule_data::DataError::Io(e)))?;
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
                                    .send(ampoule_sandbox::TerminalEvent::Input(
                                        buffer[..n].to_vec(),
                                    ))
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
                            let resize = ampoule_sandbox::TerminalEvent::Resize {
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
            let mut run = session.finish()?;
            run.receipt.policy = Some(policy_source.to_string());
            let applied = if args.apply {
                run.apply()?;
                true
            } else {
                false
            };
            let line = policy_line(&rules, &run.receipt.decisions);
            let mut report = format!(
                "\nampoule: {}; changes: {}; {}; {}\n",
                ended(&outcome.exit),
                changes(&run.receipt),
                if applied {
                    "applied to the project"
                } else {
                    "not applied"
                },
                usage_text(&run.usage)
            );
            if let Some(line) = &line {
                report.push_str(&format!(
                "ampoule: requests to hosts the policy does not allow were refused; to allow them, put this line in the policy: {line}\n"
            ));
            }
            let mut json = document(Some(&outcome), &run, applied, key)?;
            json["policy_line"] = json!(line);
            Ok(Answer {
                text: String::new(),
                report: Some(report),
                json,
            })
        },
    )
}

/// The project folder `dir`, or the current folder, made absolute.
fn project_dir(dir: Option<PathBuf>) -> Result<PathBuf, CliError> {
    let dir = match dir {
        Some(dir) => dir,
        None => std::env::current_dir()
            .map_err(|error| CliError::Data(ampoule_data::DataError::Io(error)))?,
    };
    fs::canonicalize(&dir)
        .map_err(|error| CliError::Usage(format!("{} cannot be used ({error})", dir.display())))
}

/// `ampoule policy init` (ADR 0055): writes the default policy, with a comment on each field, as
/// the workspace's policy. Refused when one is there.
pub fn policy_init(dir: Option<PathBuf>, init: bool) -> Result<Answer, CliError> {
    let source = project_dir(dir)?;
    let locations = ampoule_data::Locations::here()?;
    let workspace = workspace(&locations, &source, init)?;
    let path = locations.policy_file(&workspace)?;
    if path.exists() {
        return Err(CliError::PolicyExists(path));
    }
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let text = ampoule_policy::default_text(std::env::consts::ARCH, processors)?;
    // Written beside its place and renamed in, so an interruption leaves no half a file.
    let beside = path.with_extension("toml.tmp");
    fs::write(&beside, text)
        .and_then(|()| fs::rename(&beside, &path))
        .map_err(|error| CliError::Data(ampoule_data::DataError::Io(error)))?;
    Ok(Answer {
        text: format!("{}\n", path.display()),
        report: None,
        json: json!({ "path": path.display().to_string(), "exists": true }),
    })
}

/// `ampoule policy path` (ADR 0055): where the workspace's policy is, and whether it is there.
pub fn policy_path(dir: Option<PathBuf>) -> Result<Answer, CliError> {
    let source = project_dir(dir)?;
    let locations = ampoule_data::Locations::here()?;
    let workspace = locations.workspace_of(&source)?;
    let path = locations.policy_file(&workspace)?;
    let exists = path.is_file();
    Ok(Answer {
        text: format!("{}\n", path.display()),
        report: None,
        json: json!({ "path": path.display().to_string(), "exists": exists }),
    })
}

//! Multi-command VM sessions: `poet-sandbox session run` and JSONL `poet-sandbox vm session`.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use poet_sandbox::{
    Adoption, CloneCommand, ClonePriority, CloneSource, ForkId, ForkRequest, GuestCommand,
    GuestExit, KeepOutcome, OutputSink, Stream,
};
use poet_sandbox_policy::Source;
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;
use crate::session::{error_event, output_event, parse_line, refused_event, Line, Utf8Pieces};

use super::branch::{clone_fields_json, swarm_clones_json};
use super::{
    apply_run, changes, document, ended, here, parse_seeds, passthrough, policy_line, prepare,
    prepare_zero_config, project_dir, refusal_exit, refused_line, session_policy, usage_text,
    PreparedZeroConfig, ZeroConfigVmArgs,
};

/// How often the sandbox session looks at Ctrl-C while it waits for the next line.
const LINE_POLL: Duration = Duration::from_millis(50);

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

/// `poet-sandbox session run`: runs another command inside the current project's latest kept copy
/// (or an explicit `--id`, or a fresh kept copy if none exists yet), keeping the copy for
/// subsequent checkpoints, rewinds, commands, `poet-sandbox diff`, `poet-sandbox apply` and
/// `poet-sandbox discard`.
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
        "poet-sandbox: {}; changes: {}; kept {} (checkpoint with `poet-sandbox session checkpoint`, review with `poet-sandbox diff`); {}\n",
        ended(&outcome.exit),
        changes(&run.receipt),
        kept_id,
        usage_text(&run.usage)
    );
    if let Some(line) = &line {
        report.push_str(&format!(
            "poet-sandbox: requests to hosts the policy does not allow were refused; pass --allow-host or put this line in the policy: {line}\n"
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

/// Writes one event as one line of standard output.
fn emit(out: &Mutex<io::Stdout>, event: &Json) -> Result<(), CliError> {
    let mut out = out.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    writeln!(out, "{event}")
        .and_then(|()| out.flush())
        .map_err(|error| CliError::Data(poet_sandbox_data::DataError::Io(error)))
}

fn stream_index(stream: Stream) -> usize {
    match stream {
        Stream::Stdout => 0,
        Stream::Stderr => 1,
    }
}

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
                "'{id}' is not a kept copy's id; `poet-sandbox kept list` shows them"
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
                "poet-sandbox: auto-detected toolchains: {}",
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

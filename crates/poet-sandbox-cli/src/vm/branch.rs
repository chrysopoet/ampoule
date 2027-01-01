//! Warm-world branching CLI commands: `poet-sandbox swarm` and `poet-sandbox fork`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use poet_sandbox::{
    Adoption, CloneCommand, CloneEnd, ClonePriority, ForkRequest, GuestCommand, KeepOutcome,
};
use poet_sandbox_vm::Vm;
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

use super::{ended, prepare_zero_config, usage_json, PreparedZeroConfig, ZeroConfigVmArgs};

fn outcome_json(outcome: &poet_sandbox::GuestOutcome) -> Json {
    json!({
        "exit": poet_sandbox_receipt::exit_json(&outcome.exit),
        "stdout": String::from_utf8_lossy(&outcome.stdout),
        "stderr": String::from_utf8_lossy(&outcome.stderr),
        "truncated": outcome.truncated,
    })
}

pub(super) fn clone_fields_json(
    vm: &Vm,
    end: &CloneEnd,
) -> Result<(Json, Json, Json, Json, Json), CliError> {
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

pub(super) fn swarm_clones_json(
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

/// `poet-sandbox swarm`: boots one warm VM world until the command reads standard input, then fans
/// out parallel clones — one per `--input` / `--inputs-file` entry — returning each clone's
/// outcome, usage, changeset and signed receipt.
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
        "poet-sandbox: swarm ran {} clones from {} ({:.1} MiB warm state, {}ms)\n",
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

/// `poet-sandbox fork`: boots one warm VM world, speculatively forks it on `--call`, and adopts it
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
                "poet-sandbox: fork {} matched ({}, {}ms)\n",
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
                "poet-sandbox: fork {} missed ({}, {}ms)\n",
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

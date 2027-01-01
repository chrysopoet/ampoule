//! `poet-sandbox seed`: the seeds of a workspace, made from a kept copy, listed and deleted. The rules
//! are the libraries': what a seed holds, where the store is, and how an image is checked. This
//! module reads the arguments, asks when it must, and prints.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use poet_sandbox::KeptId;
use poet_sandbox_vm::{SeedInfo, Vm};
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

/// What `seed` was asked to do.
pub enum Action {
    /// Make a seed of a kept copy's folder.
    Make {
        kept: String,
        path: String,
        only: Vec<String>,
        label: String,
    },
    /// Every seed of the workspace.
    List { workspace: Option<PathBuf> },
    /// Remove a seed.
    Delete {
        digest: String,
        workspace: Option<PathBuf>,
        yes: bool,
    },
}

fn info_json(info: &SeedInfo) -> Json {
    json!({
        "digest": info.digest,
        "bytes": info.bytes,
        "label": info.label,
        "path": info.path,
        "made": info.made,
    })
}

fn line(info: &SeedInfo) -> String {
    format!(
        "{}  {} bytes  {}  {}\n",
        info.digest, info.bytes, info.path, info.label
    )
}

/// Asks the user to type `digest` before `question` is done, or takes `yes`. With no terminal to
/// ask on, it needs `--yes`.
fn confirm(question: &str, digest: &str, yes: bool) -> Result<(), CliError> {
    if yes {
        return Ok(());
    }
    if !crate::vm::interactive() {
        return Err(CliError::Usage(format!(
            "{question}: this needs a confirmation; give --yes"
        )));
    }
    let mut err = io::stderr().lock();
    let _ = write!(err, "{question}. Type the seed's digest to confirm: ");
    let _ = err.flush();
    let mut answer = String::new();
    io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|error| CliError::Usage(format!("standard input cannot be read ({error})")))?;
    if answer.trim() == digest {
        Ok(())
    } else {
        Err(CliError::Usage(
            "not confirmed; nothing was done".to_string(),
        ))
    }
}

fn answer(text: String, report: Option<String>, json: Json) -> Answer {
    Answer {
        exit: 0,
        text,
        report,
        json,
    }
}

/// Does what `action` says.
pub fn run(action: Action) -> Result<Answer, CliError> {
    let vm = Vm::here(std::sync::Arc::default())?;
    match action {
        Action::Make {
            kept,
            path,
            only,
            label,
        } => {
            let id = KeptId::parse(&kept).ok_or_else(|| {
                CliError::Usage(format!(
                    "'{kept}' is not a kept copy's id: 32 lowercase hex digits, as `poet-sandbox kept list` shows"
                ))
            })?;
            let made = vm.make_seed(&id, &path, &only, &label)?;
            let seed = &made.seed;
            // What --only named and the copy did not have is said, not refused.
            let report = (!made.missing.is_empty()).then(|| {
                format!(
                    "poet-sandbox: not in the copy, so not in the seed: {}\n",
                    made.missing.join(", ")
                )
            });
            Ok(answer(
                line(seed),
                report,
                json!({
                    "digest": seed.digest,
                    "bytes": seed.bytes,
                    "label": seed.label,
                    "path": seed.path,
                    "missing": made.missing,
                }),
            ))
        }
        Action::List { workspace } => {
            let dir = crate::vm::project_dir(workspace)?;
            let seeds = vm.seeds(&dir)?.list()?;
            let text: String = seeds.iter().map(line).collect();
            let rows: Vec<Json> = seeds.iter().map(info_json).collect();
            Ok(answer(text, None, json!({ "seeds": rows })))
        }
        Action::Delete {
            digest,
            workspace,
            yes,
        } => {
            if !poet_sandbox::is_sha256(&digest) {
                return Err(CliError::Usage(format!(
                    "'{digest}' is not a seed's digest: 64 lowercase hex digits, as `poet-sandbox seed list` shows"
                )));
            }
            let dir = crate::vm::project_dir(workspace)?;
            let store = vm.seeds(&dir)?;
            let info = store
                .list()?
                .into_iter()
                .find(|info| info.digest == digest)
                .ok_or(poet_sandbox::Error::SeedNotFound {
                    digest: digest.clone(),
                })?;
            confirm(
                &format!("delete the seed of {} ({})", info.path, info.label),
                &digest,
                yes,
            )?;
            store.delete(&digest)?;
            Ok(answer(
                format!("deleted {digest}\n"),
                None,
                json!({ "deleted": digest }),
            ))
        }
    }
}

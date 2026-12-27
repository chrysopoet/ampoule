//! `ampoule kept`: the kept copies of the VM sandbox, listed, shown, applied, discarded,
//! and deleted. The rules are the libraries': what changed, whether it may be applied, and
//! where kept copies are. This module reads the arguments, asks when it must, and prints.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use ampoule_sandbox::{Change, Changeset, Conflicts, KeptCopies, KeptId, KeptInfo, Pending};
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

/// What `kept` was asked to do.
pub enum Action {
    /// Every kept copy.
    List,
    /// One copy's changes.
    Show { id: String },
    /// Write a copy's changes to its source.
    Apply {
        id: String,
        paths: Vec<PathBuf>,
        yes: bool,
        review: crate::Review,
    },
    /// Put the source's version back in a copy.
    Discard {
        id: String,
        paths: Vec<PathBuf>,
        yes: bool,
        review: crate::Review,
    },
    /// Remove a copy.
    Delete {
        id: String,
        yes: bool,
        review: crate::Review,
    },
    /// The copy's changes as a git patch, to standard output or to a file.
    Patch {
        id: String,
        paths: Vec<PathBuf>,
        out: Option<PathBuf>,
    },
    /// A branch in the source's repository, with the copy's changes as one commit.
    Branch { id: String, name: String },
}

fn review_selection(
    review: &crate::Review,
    operation: &str,
    info: &KeptInfo,
    paths: &[PathBuf],
    listed: &Pending,
    wanted: &Changeset,
) -> Result<Option<Answer>, CliError> {
    if !review.dry_run && review.expect.is_none() {
        return Ok(None);
    }
    let effect = match operation {
        "apply" => "write selected changes to source",
        "discard" if paths.is_empty() => "discard copy changes except source conflicts",
        "discard" => "restore selected paths from source including conflicts",
        _ => "delete entire copy and preserve source",
    };
    let mut document = info_json(info, listed.changeset.len());
    let stamps: Vec<Json> = listed.seen.iter().map(|(path, entry)| {
        json!({"path":ampoule_sandbox::relative_text(path),"stamp":entry.map(|e| (e.kind.as_str(),e.changed.seconds,e.changed.nanoseconds))})
    }).collect();
    document["operation"] = json!(operation);
    document["effect"] = json!(effect);
    document["paths"] = json!(paths);
    document["selection"] = ampoule_receipt::changeset_json(wanted);
    document["entries"] = json!(stamps);
    if let Some(path) = &review.expect {
        let bytes = std::fs::read(path)
            .map_err(|e| CliError::Usage(format!("cannot read preview {}: {e}", path.display())))?;
        let expected: Json = serde_json::from_slice(&bytes)
            .map_err(|_| CliError::Usage("expected a JSON dry run".into()))?;
        if expected != document {
            return Err(CliError::Usage(
                "stale kept selection. Repeat --dry-run before retrying".into(),
            ));
        }
        return Ok(None);
    }
    Ok(Some(answer(
        format!(
            "{effect}\ncopy: {}\nsource: {}\n{}",
            info.id,
            info.source.display(),
            lines(wanted)
        ),
        document,
    )))
}

fn id_of(text: &str) -> Result<KeptId, CliError> {
    KeptId::parse(text).ok_or_else(|| {
        CliError::Usage(format!(
            "'{text}' is not a kept copy's id: 32 lowercase hex digits, as `ampoule kept list` shows"
        ))
    })
}

fn info_of(store: &impl KeptCopies, id: &KeptId) -> Result<KeptInfo, CliError> {
    Ok(store.info(id)?)
}

fn info_json(info: &KeptInfo, pending: usize) -> Json {
    json!({
        "id": info.id.as_str(),
        "source": info.source.display().to_string(),
        "made": info.made,
        "pending": pending,
    })
}

/// The changes as lines for people: `+`, `~` or `-`, then the path, a directory's with `/`.
fn lines(set: &Changeset) -> String {
    let mut text = String::new();
    for (mark, list) in [("+", &set.added), ("~", &set.changed), ("-", &set.deleted)] {
        for change in list {
            let slash = if change.kind == ampoule_sandbox::Kind::Directory {
                "/"
            } else {
                ""
            };
            text.push_str(&format!("{mark} {}{slash}\n", change.path.display()));
        }
    }
    text
}

/// The listed changes named by `paths`: each change at a path or below it. With no paths, all.
/// A path that names no change is refused.
fn chosen(listed: &Pending, paths: &[PathBuf]) -> Result<Changeset, CliError> {
    if paths.is_empty() {
        return Ok(listed.changeset.clone());
    }
    for path in paths {
        if !listed
            .changeset
            .paths()
            .any(|change| change.starts_with(path))
        {
            return Err(CliError::Usage(format!(
                "{} is not a change of the copy; `ampoule kept show` lists them",
                path.display()
            )));
        }
    }
    let keep = |list: &[Change]| -> Vec<Change> {
        list.iter()
            .filter(|change| paths.iter().any(|path| change.path.starts_with(path)))
            .cloned()
            .collect()
    };
    Ok(Changeset {
        added: keep(&listed.changeset.added),
        changed: keep(&listed.changeset.changed),
        deleted: keep(&listed.changeset.deleted),
    })
}

/// Asks the user to type the copy's id, on a terminal; without one, `--yes` is needed. A wrong or
/// empty answer refuses, and nothing is done.
fn confirm(question: &str, id: &KeptId, yes: bool) -> Result<(), CliError> {
    if yes {
        return Ok(());
    }
    if !crate::vm::interactive() {
        return Err(CliError::Usage(format!(
            "{question}: this needs a confirmation; give --yes"
        )));
    }
    let mut err = io::stderr().lock();
    let _ = write!(err, "{question}. Type the kept copy's id to confirm: ");
    let _ = err.flush();
    let mut answer = String::new();
    io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|error| CliError::Usage(format!("standard input cannot be read ({error})")))?;
    if answer.trim() == id.as_str() {
        Ok(())
    } else {
        Err(CliError::Usage(
            "not confirmed; nothing was done".to_string(),
        ))
    }
}

fn answer(text: String, json: Json) -> Answer {
    Answer {
        exit: 0,
        text,
        report: None,
        json,
    }
}

/// Does what `action` says.
pub fn run(action: Action) -> Result<Answer, CliError> {
    let store = ampoule_vm::Vm::here(std::sync::Arc::default())?.kept();
    match action {
        Action::List => {
            let mut rows = vec![];
            let mut text = String::new();
            for info in store.list()? {
                let pending = store.open(&info.id)?.list()?.changeset.len();
                text.push_str(&format!(
                    "{}  {} changes  {}\n",
                    info.id,
                    pending,
                    info.source.display(),
                ));
                rows.push(info_json(&info, pending));
            }
            Ok(answer(text, json!({ "kept": rows })))
        }
        Action::Show { id } => {
            let id = id_of(&id)?;
            let info = info_of(&store, &id)?;
            let listed = store.open(&id)?.list()?;
            let mut document = info_json(&info, listed.changeset.len());
            document["changeset"] = ampoule_receipt::changeset_json(&listed.changeset);
            Ok(answer(lines(&listed.changeset), document))
        }
        Action::Apply {
            id,
            paths,
            yes,
            review,
        } => {
            let id = id_of(&id)?;
            let info = info_of(&store, &id)?;
            let listed = store.open(&id)?.list()?;
            let wanted = chosen(&listed, &paths)?;
            if let Some(preview) =
                review_selection(&review, "apply", &info, &paths, &listed, &wanted)?
            {
                return Ok(preview);
            }
            if paths.is_empty() {
                confirm(
                    &format!(
                        "apply all {} changes to {}",
                        wanted.len(),
                        info.source.display()
                    ),
                    &id,
                    yes,
                )?;
            }
            let selected = listed.only(&wanted);
            let mut copy = store.open_reviewed(&id, listed)?;
            let applied = copy.apply(&selected)?;
            let refused_json: Vec<Json> = applied
                .refused
                .iter()
                .map(|refusal| {
                    json!({
                        "path": ampoule_sandbox::relative_text(&refusal.path),
                        "code": refusal.error.code().as_str(),
                        "message": refusal.error.to_string(),
                    })
                })
                .collect();
            let refused_text: String = applied
                .refused
                .iter()
                .map(|refusal| {
                    format!(
                        "! {}  {}\n",
                        refusal.path.display(),
                        refusal.error.code().as_str()
                    )
                })
                .collect();
            let mut out = answer(
                format!("{}{}", lines(&applied.written), refused_text),
                json!({
                    "applied": ampoule_receipt::changeset_json(&applied.written),
                    "refused": refused_json,
                }),
            );
            if !refused_json.is_empty() {
                let inspect = format!("ampoule kept show {id}");
                let status = if applied.written.is_empty() {
                    "refused"
                } else {
                    "partial"
                };
                out.text.push_str(&format!("{status}: resolve the refused paths and inspect with `{inspect}` before retrying\n"));
                out.json["status"] = json!(status);
                out.json["remaining"] =
                    json!(refused_json.iter().map(|r| &r["path"]).collect::<Vec<_>>());
                out.json["inspect"] = json!(inspect);
                out.exit = 2;
            }
            Ok(out)
        }
        Action::Discard {
            id,
            paths,
            yes,
            review,
        } => {
            let id = id_of(&id)?;
            let info = info_of(&store, &id)?;
            let listed = store.open(&id)?.list()?;
            let wanted = chosen(&listed, &paths)?;
            if let Some(preview) =
                review_selection(&review, "discard", &info, &paths, &listed, &wanted)?
            {
                return Ok(preview);
            }
            // A bulk discard leaves a conflict for the person to name; a named one takes the caller's
            // version.
            let conflicts = if paths.is_empty() {
                confirm(
                    &format!("discard all {} changes of the copy", wanted.len()),
                    &id,
                    yes,
                )?;
                Conflicts::Skip
            } else {
                Conflicts::Take
            };
            let mut copy = store.open_reviewed(&id, listed)?;
            let discarded = copy.discard(&wanted, conflicts)?;
            let skipped: Vec<String> = discarded
                .skipped
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            let skipped_text: String = skipped
                .iter()
                .map(|path| {
                    format!(
                        "! {path}  changed on both sides; name it to take the source's version\n"
                    )
                })
                .collect();
            let mut out = answer(
                format!("{}{}", lines(&discarded.discarded), skipped_text),
                json!({
                    "discarded": ampoule_receipt::changeset_json(&discarded.discarded),
                    "skipped": skipped,
                }),
            );
            out.exit = if skipped.is_empty() { 0 } else { 2 };
            Ok(out)
        }
        Action::Patch { id, paths, out } => {
            let id = id_of(&id)?;
            let copy = store.open(&id)?;
            let patch = if paths.is_empty() {
                copy.patch()?
            } else {
                copy.patch_only(&chosen(&copy.list()?, &paths)?)?
            };
            match out {
                None => Ok(answer(patch.clone(), json!({ "patch": patch }))),
                Some(path) => {
                    // A file that exists is not replaced: it may be the user's own.
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                        .map_err(|error| {
                            CliError::Usage(format!(
                                "{} cannot be created ({error}); choose a new file",
                                path.display()
                            ))
                        })?;
                    file.write_all(patch.as_bytes()).map_err(|error| {
                        CliError::Sandbox(ampoule_sandbox::Error::WorkspaceFailed(error))
                    })?;
                    Ok(answer(
                        String::new(),
                        json!({ "written": path.display().to_string(), "bytes": patch.len() }),
                    ))
                }
            }
        }
        Action::Branch { id, name } => {
            let id = id_of(&id)?;
            let copy = store.open(&id)?;
            let commit = copy.branch(&name)?;
            Ok(answer(
                format!("{name} {commit}\n"),
                json!({ "branch": name, "commit": commit }),
            ))
        }
        Action::Delete { id, yes, review } => {
            let id = id_of(&id)?;
            let info = info_of(&store, &id)?;
            let listed = store.open(&id)?.list()?;
            if let Some(preview) =
                review_selection(&review, "delete", &info, &[], &listed, &listed.changeset)?
            {
                return Ok(preview);
            }
            confirm(
                &format!("delete the kept copy of {}", info.source.display()),
                &id,
                yes,
            )?;
            store.delete_reviewed(&id, &listed)?;
            Ok(answer(
                format!("deleted {id}\n"),
                json!({ "deleted": id.as_str() }),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_chooses_the_changes_at_it_and_below_it() {
        let listed = Pending {
            changeset: Changeset {
                added: vec![
                    Change::directory("docs"),
                    Change::file("docs/a.md"),
                    Change::file("top.txt"),
                ],
                ..Changeset::default()
            },
            ..Pending::default()
        };
        let set = chosen(&listed, &[PathBuf::from("docs")]).unwrap();
        assert_eq!(
            set.added,
            [Change::directory("docs"), Change::file("docs/a.md")]
        );
        assert_eq!(chosen(&listed, &[]).unwrap(), listed.changeset);
        assert!(matches!(
            chosen(&listed, &[PathBuf::from("nope")]),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn changes_are_shown_one_per_line_with_their_mark() {
        let set = Changeset {
            added: vec![Change::directory("d")],
            changed: vec![Change::file("c")],
            deleted: vec![Change::file("x")],
        };
        assert_eq!(lines(&set), "+ d/\n~ c\n- x\n");
    }

    #[test]
    fn an_id_that_is_not_one_is_a_usage_error() {
        assert!(matches!(id_of("nope"), Err(CliError::Usage(_))));
    }
}

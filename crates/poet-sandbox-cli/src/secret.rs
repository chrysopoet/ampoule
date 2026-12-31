//! `poet-sandbox secret set` and `poet-sandbox secret delete`: a workspace's secrets, kept in the
//! system's secret store. The rules are `poet-sandbox-vm`'s; this module reads the value and prints.

use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

use serde_json::json;

use crate::error::CliError;
use crate::output::Answer;

/// Keeps the value on standard input as the secret `name` of the workspace of `dir`.
pub fn set(name: String, dir: Option<PathBuf>) -> Result<Answer, CliError> {
    let project = crate::vm::project_dir(dir)?;
    let secrets = poet_sandbox_vm::Secrets::here()?;
    let workspace = secrets.locations().workspace_of(&project)?;
    let value = read_value(&name)?;
    let replaced = secrets.write(&project, &name, &value)?;
    Ok(Answer {
        exit: 0,
        text: format!(
            "{} the secret {name} of the workspace {}\n",
            if replaced { "replaced" } else { "kept" },
            workspace.name
        ),
        report: None,
        json: json!({
            "name": name,
            "workspace": workspace.name.as_str(),
            "replaced": replaced,
        }),
    })
}

/// Removes the secret `name` of the workspace of `dir`, after the user types its name (or `--yes`).
pub fn delete(name: String, dir: Option<PathBuf>, yes: bool) -> Result<Answer, CliError> {
    let project = crate::vm::project_dir(dir)?;
    let secrets = poet_sandbox_vm::Secrets::here()?;
    let workspace = secrets.locations().workspace_of(&project)?;
    confirm(&name, yes)?;
    let deleted = secrets.delete(&project, &name)?;
    Ok(Answer {
        exit: 0,
        text: if deleted {
            format!(
                "deleted the secret {name} of the workspace {}\n",
                workspace.name
            )
        } else {
            format!(
                "the workspace {} has no secret {name}; nothing was deleted\n",
                workspace.name
            )
        },
        report: None,
        json: json!({
            "name": name,
            "workspace": workspace.name.as_str(),
            "deleted": deleted,
        }),
    })
}

/// The value: on a terminal, one line typed without echo; otherwise all of standard input. Newlines
/// at its end are not part of it, as an editor or `echo` adds one.
fn read_value(name: &str) -> Result<Vec<u8>, CliError> {
    let unreadable =
        |error: io::Error| CliError::Usage(format!("standard input cannot be read ({error})"));
    let mut value = Vec::new();
    if crate::vm::interactive() {
        let mut err = io::stderr().lock();
        let _ = write!(err, "The value of {name} (not shown): ");
        let _ = err.flush();
        let echo = NoEcho::enter();
        io::stdin()
            .lock()
            .read_until(b'\n', &mut value)
            .map_err(unreadable)?;
        drop(echo);
        let _ = writeln!(err);
    } else {
        io::stdin().read_to_end(&mut value).map_err(unreadable)?;
    }
    while matches!(value.last(), Some(b'\n' | b'\r')) {
        value.pop();
    }
    Ok(value)
}

/// The terminal without echo while this lives, so a typed value is not shown. Standard input that
/// is not a terminal is left as it is.
struct NoEcho {
    original: Option<rustix::termios::Termios>,
}

impl NoEcho {
    fn enter() -> NoEcho {
        let stdin = io::stdin();
        let Ok(original) = rustix::termios::tcgetattr(&stdin) else {
            return NoEcho { original: None };
        };
        let mut quiet = original.clone();
        quiet.local_modes.remove(rustix::termios::LocalModes::ECHO);
        let set = rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &quiet);
        NoEcho {
            original: set.ok().map(|()| original),
        }
    }
}

impl Drop for NoEcho {
    fn drop(&mut self) {
        if let Some(original) = &self.original {
            let _ = rustix::termios::tcsetattr(
                io::stdin(),
                rustix::termios::OptionalActions::Now,
                original,
            );
        }
    }
}

/// Asks the user to type the secret's name, on a terminal; without one, `--yes` is needed. A wrong
/// or empty answer refuses, and nothing is deleted.
fn confirm(name: &str, yes: bool) -> Result<(), CliError> {
    if yes {
        return Ok(());
    }
    if !crate::vm::interactive() {
        return Err(CliError::Usage(format!(
            "deleting the secret {name} needs a confirmation; give --yes"
        )));
    }
    let mut err = io::stderr().lock();
    let _ = write!(err, "Delete the secret {name}. Type its name to confirm: ");
    let _ = err.flush();
    let mut answer = String::new();
    io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|error| CliError::Usage(format!("standard input cannot be read ({error})")))?;
    if answer.trim() == name {
        Ok(())
    } else {
        Err(CliError::Usage(
            "not confirmed; nothing was deleted".to_string(),
        ))
    }
}

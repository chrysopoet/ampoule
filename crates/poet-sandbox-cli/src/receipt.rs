//! `poet-sandbox receipt verify` and `poet-sandbox receipt key`, the key in the secret store. The
//! rules are the receipt crate's;
//! this module reads the document and prints.

use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::PathBuf;

use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

/// Verifies the run's document in `file`, or on standard input.
pub fn verify(file: Option<PathBuf>) -> Result<Answer, CliError> {
    let text = match &file {
        Some(path) => fs::read_to_string(path)
            .map_err(|error| CliError::Usage(format!("cannot read {}: {error}", path.display())))?,
        None => {
            if io::stdin().is_terminal() {
                return Err(CliError::Usage(
                    "no document: give --file, or pipe a run's JSON into standard input"
                        .to_string(),
                ));
            }
            let mut text = String::new();
            io::stdin()
                .read_to_string(&mut text)
                .map_err(|error| CliError::Usage(format!("cannot read standard input: {error}")))?;
            text
        }
    };
    let document: Json = serde_json::from_str(&text).map_err(|error| {
        poet_sandbox_receipt::Error::Malformed(format!("it is not JSON ({error})"))
    })?;
    let verified = poet_sandbox_receipt::verify(&document)?;
    // Whether it is this user's key needs the key, which is read and never made here. A system with
    // no secret store has no key to compare: `null`.
    let mine = match poet_sandbox_vm::Secrets::here()?.find_receipt_key() {
        Ok(key) => Some(key.is_some_and(|key| key.public_key() == verified.public_key)),
        Err(poet_sandbox_vm::VmError::Secrets(
            poet_sandbox_secrets::SecretError::Unsupported { .. },
        )) => None,
        Err(error) => return Err(error.into()),
    };
    Ok(Answer {
        exit: 0,
        text: format!(
            "valid: signed by {}{}\n",
            verified.public_key,
            match mine {
                Some(true) => " (this user's key)",
                Some(false) => "",
                None => " (no secret store on this system to compare with this user's key)",
            }
        ),
        report: None,
        json: json!({
            "valid": true,
            "public_key": verified.public_key,
            "this_users_key": mine,
        }),
    })
}

/// This user's public key, made if there is none yet.
pub fn show_key() -> Result<Answer, CliError> {
    let public_key = poet_sandbox_vm::Secrets::here()?
        .receipt_key()?
        .public_key();
    Ok(Answer {
        exit: 0,
        text: format!("{public_key}\n"),
        report: None,
        json: json!({ "public_key": public_key }),
    })
}

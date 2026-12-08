//! `ampoule receipt verify` and `ampoule receipt key` (ADR 0019). The rules are the receipt crate's;
//! this module reads the document and prints.

use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::PathBuf;

use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

fn key() -> Result<ampoule_receipt::ReceiptKey, CliError> {
    let locations = ampoule_data::Locations::here()?;
    Ok(ampoule_receipt::ReceiptKey::load_or_create(
        &locations.receipt_key_file(),
    )?)
}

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
    let document: Json = serde_json::from_str(&text)
        .map_err(|error| ampoule_receipt::Error::Malformed(format!("it is not JSON ({error})")))?;
    let verified = ampoule_receipt::verify(&document)?;
    let mine = key()?.public_key() == verified.public_key;
    Ok(Answer {
        exit: 0,
        text: format!(
            "valid: signed by {}{}\n",
            verified.public_key,
            if mine { " (this user's key)" } else { "" }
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
    let public_key = key()?.public_key();
    Ok(Answer {
        exit: 0,
        text: format!("{public_key}\n"),
        report: None,
        json: json!({ "public_key": public_key }),
    })
}

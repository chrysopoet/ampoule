//! What each command prints: text for people, and JSON for scripts. The JSON shapes are described by
//! `ampoule schema` (see `schema.rs`), and the tests check real output against them.

use serde_json::Value as Json;

/// A command's answer: text for standard output, an optional report for people on standard error,
/// and the JSON that replaces both with `--json`.
#[derive(Default)]
pub struct Answer {
    pub text: String,
    pub report: Option<String>,
    pub json: Json,
    /// The exit code when the command did only some of what it was asked, such as an apply that
    /// refused a path (ADR 0054); 0 when it did all of it.
    pub exit: u8,
}

pub fn json_text(value: &Json) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_default()
    )
}

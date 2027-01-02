//! What each command prints: text for people, and JSON for scripts. The JSON shapes are described by
//! `poet-sandbox schema` (see `schema.rs`), and the tests check real output against them.

use serde_json::Value as Json;

/// A command's answer: text for standard output, an optional report for people on standard error,
/// and the JSON that replaces both with `--json`.
#[derive(Default)]
pub struct Answer {
    pub text: String,
    pub report: Option<String>,
    pub json: Json,
    /// The exit code when the command did only some of what it was asked, such as an apply that
    /// refused a path; 0 when it did all of it.
    pub exit: u8,
}

pub fn json_text(value: &Json) -> String {
    format!("{}\n", serde_json::to_string(value).unwrap_or_default())
}

pub fn pretty_json_text(value: &Json) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_text_is_compact_single_line() {
        let value = json!({"ok": true, "nested": {"count": 3}});
        let compact = json_text(&value);
        assert_eq!(compact.lines().count(), 1);
        assert!(compact.len() < pretty_json_text(&value).len());
    }
}

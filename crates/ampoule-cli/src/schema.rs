//! The JSON Schema of every `--json` output, as `ampoule schema` prints them. They are written here,
//! next to the printers in `output.rs`, and the tests check real output against them. No command
//! reads input, so the document's input part is empty.

use serde_json::{json, Value as Json};

use crate::error::all_codes;

/// The whole document: the shared definitions, and one schema per output.
pub fn document() -> Json {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "ampoule JSON interface",
        "description": "Every --json output of ampoule. Each output schema lives under outputs; its definitions are in $defs. `sandbox run` reads its policy, a TOML file, from --policy or standard input; its schema is under input. `run` starts the program given after --, with no shell: it may print anything, and its standard output goes to ampoule's standard error with --json.",
        "input": {
            "sandbox_run_policy": ampoule_policy::schema(),
        },
        "$defs": {
            "error": { "type": "object", "required": ["error"], "additionalProperties": false,
                "properties": { "error": { "type": "object", "required": ["code", "message"], "additionalProperties": false,
                    "properties": {
                        "code": { "enum": all_codes(), "description": "Stable. Scripts match this, never the message." },
                        "message": { "type": "string", "description": "For people; its wording may change." },
                    } } } },
        },
        "outputs": {
            "run": { "type": "object", "required": ["exit_code", "timed_out", "elapsed_ms", "peak_memory_bytes"], "additionalProperties": false,
                "properties": {
                    "exit_code": { "type": ["integer", "null"], "description": "The program's exit code; null when a signal or the time limit ended it." },
                    "timed_out": { "type": "boolean", "description": "Whether the time limit was reached, and the program and everything it started were stopped." },
                    "elapsed_ms": { "type": "number", "minimum": 0, "description": "The time from starting the program until it ended, in milliseconds." },
                    "peak_memory_bytes": { "type": "integer", "minimum": 0, "description": "The largest resident memory of the program's own process, in bytes. A process it started is not counted." },
                } },
            "sandbox_run": sandbox_run_output(),
            "error": { "$ref": "#/$defs/error" },
        },
    })
}

/// The `--json` output of `sandbox run` (ADR 0009): the outcome, the changes, the receipt (ADR 0008),
/// and whether they were applied. The receipt holds no secret value.
fn sandbox_run_output() -> Json {
    let list = json!({"type": "array", "items": {"type": "string"}});
    json!({
        "type": "object",
        "required": ["outcome", "changeset", "receipt", "applied"],
        "additionalProperties": false,
        "properties": {
            "outcome": {"type": "object", "required": ["exit", "stdout", "stderr", "truncated"], "additionalProperties": false, "properties": {
                "exit": {"description": "How the command ended: {code}, {signal}, {timed_out: true}, {not_started: reason}."},
                "stdout": {"type": "string"},
                "stderr": {"type": "string"},
                "truncated": {"type": "boolean"}
            }},
            "changeset": {"type": "object", "required": ["added", "changed", "deleted"], "additionalProperties": false, "properties": {
                "added": list, "changed": list, "deleted": list
            }},
            "receipt": {"type": "object", "additionalProperties": false, "properties": {
                "image_digest": {"type": "string"},
                "grants": {"type": "array"},
                "hosts": {"type": "array", "items": {"type": "string"}},
                "bindings": {"type": "array"},
                "decisions": {"type": "array"},
                "changeset": {"type": "object"},
                "checks": {"type": "object"},
                "exit": {"type": "object"}
            }},
            "applied": {"type": "boolean"}
        }
    })
}

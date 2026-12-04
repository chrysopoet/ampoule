//! The JSON Schema of every `--json` output, as `ampoule schema` prints them. They are written here,
//! next to the printers in `output.rs`, and the tests check real output against them. No command
//! reads input, so the document's input part is empty.

use serde_json::{json, Value as Json};

use crate::error::CODES;

/// The whole document: the shared definitions, and one schema per output.
pub fn document() -> Json {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "ampoule JSON interface",
        "description": "Every --json output of ampoule. Each output schema lives under outputs; its definitions are in $defs. No command reads input. `run` starts the program given after --, with no shell: it may print anything, and its standard output goes to ampoule's standard error with --json.",
        "input": {},
        "$defs": {
            "error": { "type": "object", "required": ["error"], "additionalProperties": false,
                "properties": { "error": { "type": "object", "required": ["code", "message"], "additionalProperties": false,
                    "properties": {
                        "code": { "enum": CODES, "description": "Stable. Scripts match this, never the message." },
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
            "error": { "$ref": "#/$defs/error" },
        },
    })
}

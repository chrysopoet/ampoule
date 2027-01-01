//! The lines of `poet-sandbox vm session`: the command lines it reads (command execution, layer
//! checkpoint/rewind, and warm-world keep/swarm/fork/adopt/discard), checked against the same
//! rules that produce its schema, and the events it writes.
//!
//! `vm session` runs only on Unix (ADR cz6e), so elsewhere only the schema is used; the parser and
//! its tests are kept on every system so the schema stays checked there too.
#![cfg_attr(not(unix), allow(dead_code))]

use std::ffi::OsString;
use std::time::Duration;

use poet_sandbox::{
    is_checkpoint_name, is_sha256, ClonePriority, SwarmWave, CHECKPOINT_NAME_PATTERN,
};
use serde_json::{json, Map, Value as Json};

/// The kind of value a field takes on an exec command line.
#[derive(Clone, Copy)]
enum Kind {
    /// A list of one or more strings.
    Words,
    /// A guest path, as a grant's (`poet_sandbox::is_guest_path`).
    GuestPath,
    /// An object of strings, each name non-empty and without `=`.
    Variables,
    /// A whole number of one or more.
    Positive,
}

/// The fields of an exec command line: its name, its kind, whether it is required, and what it is.
/// The parser checks these and only these, and the exec branch of the schema is made from them.
const FIELDS: &[(&str, Kind, bool, &str)] = &[
    (
        "argv",
        Kind::Words,
        true,
        "The program and its arguments, started with no shell.",
    ),
    (
        "dir",
        Kind::GuestPath,
        false,
        "The folder of the guest to start in; /work, the copy of the project, when absent.",
    ),
    (
        "env",
        Kind::Variables,
        false,
        "Variables to set, on top of the guest's.",
    ),
    (
        "timeout_ms",
        Kind::Positive,
        false,
        "The command's time limit, in milliseconds. At the limit it is stopped in the guest, and the sandbox session goes on.",
    ),
];

/// One exec command of a sandbox session, as its line gave it.
#[derive(Debug, PartialEq)]
pub struct ExecLine {
    pub argv: Vec<OsString>,
    pub dir: Option<String>,
    pub env: Vec<(OsString, OsString)>,
    pub timeout: Option<Duration>,
}

/// One parsed operation on `poet-sandbox vm session`'s standard input.
#[derive(Debug, PartialEq)]
pub enum Line {
    /// Run a command in the session's guest.
    Exec(ExecLine),
    /// Save a named layer checkpoint of `/work`.
    Checkpoint { name: String },
    /// List saved layer checkpoints.
    Checkpoints,
    /// Rewind `/work` to a named layer checkpoint.
    Rewind { name: String },
    /// Boot/run a command until it waits on standard input and keep its warm world for clones.
    Keep { command: ExecLine, writable: bool },
    /// Fan out parallel clones of a kept warm world, optionally wave-paced.
    Swarm {
        source: String,
        inputs: Vec<String>,
        timeout: Option<Duration>,
        wave: Option<SwarmWave>,
    },
    /// Start a speculative fork of a kept warm world.
    Fork {
        source: String,
        call: String,
        timeout: Option<Duration>,
        priority: ClonePriority,
    },
    /// Adopt a speculative fork against the actual call bytes.
    Adopt { fork: u64, call: String },
    /// Discard one or more speculative forks.
    DiscardForks { forks: Vec<u64> },
}

fn check_allowed_keys(object: &Map<String, Json>, allowed: &[&str]) -> Result<(), String> {
    if let Some(unknown) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("'{unknown}' is not a field"));
    }
    Ok(())
}

fn parse_exec_fields(object: &Map<String, Json>) -> Result<ExecLine, String> {
    let mut line = ExecLine {
        argv: vec![],
        dir: None,
        env: vec![],
        timeout: None,
    };
    for (name, kind, required, _) in FIELDS {
        let Some(value) = object.get(*name) else {
            if *required {
                return Err(format!("'{name}' is missing"));
            }
            continue;
        };
        let wrong = |what: &str| format!("'{name}' must be {what}");
        match kind {
            Kind::Words => {
                let words = value
                    .as_array()
                    .filter(|words| !words.is_empty())
                    .ok_or_else(|| wrong("a list of one or more strings"))?;
                line.argv = words
                    .iter()
                    .map(|word| word.as_str().map(OsString::from))
                    .collect::<Option<_>>()
                    .ok_or_else(|| wrong("a list of one or more strings"))?;
            }
            Kind::GuestPath => {
                let path = value
                    .as_str()
                    .filter(|path| poet_sandbox::is_guest_path(path))
                    .ok_or_else(|| wrong("an absolute guest path, such as /work/src"))?;
                line.dir = Some(path.to_string());
            }
            Kind::Variables => {
                let variables = value
                    .as_object()
                    .ok_or_else(|| wrong("an object of strings"))?;
                for (key, value) in variables {
                    let value = value
                        .as_str()
                        .filter(|_| !key.is_empty() && !key.contains('='))
                        .ok_or_else(|| {
                            wrong("an object of strings, each name non-empty and without =")
                        })?;
                    line.env.push((key.into(), value.into()));
                }
            }
            Kind::Positive => {
                let ms = value
                    .as_u64()
                    .filter(|ms| *ms >= 1)
                    .ok_or_else(|| wrong("a whole number of one or more"))?;
                line.timeout = Some(Duration::from_millis(ms));
            }
        }
    }
    Ok(line)
}

fn parse_optional_timeout(object: &Map<String, Json>) -> Result<Option<Duration>, String> {
    let Some(value) = object.get("timeout_ms") else {
        return Ok(None);
    };
    let ms = value
        .as_u64()
        .filter(|ms| *ms >= 1)
        .ok_or_else(|| "'timeout_ms' must be a whole number of one or more".to_string())?;
    Ok(Some(Duration::from_millis(ms)))
}

fn parse_checkpoint_name(object: &Map<String, Json>) -> Result<String, String> {
    let value = object
        .get("name")
        .ok_or_else(|| "'name' is missing".to_string())?;
    let name = value
        .as_str()
        .filter(|s| is_checkpoint_name(s))
        .ok_or_else(|| {
            "'name' must be 1 to 64 ASCII letters, digits, '.', '_' or '-' (not '.' or '..')"
                .to_string()
        })?;
    Ok(name.to_string())
}

fn parse_source_digest(object: &Map<String, Json>) -> Result<String, String> {
    let value = object
        .get("source")
        .ok_or_else(|| "'source' is missing".to_string())?;
    let digest = value
        .as_str()
        .filter(|s| is_sha256(s))
        .ok_or_else(|| "'source' must be a 64-character lowercase hex digest".to_string())?;
    Ok(digest.to_string())
}

/// Reads one line. The message of an error says what is wrong with it, for the `refused` event.
pub fn parse_line(text: &str) -> Result<Line, String> {
    let value: Json = serde_json::from_str(text).map_err(|error| format!("not JSON ({error})"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "not a JSON object".to_string())?;
    let Some(op_val) = object.get("op") else {
        check_allowed_keys(object, &["argv", "dir", "env", "timeout_ms"])?;
        return Ok(Line::Exec(parse_exec_fields(object)?));
    };
    let op = op_val
        .as_str()
        .ok_or_else(|| "'op' must be a string".to_string())?;
    match op {
        "checkpoint" => {
            check_allowed_keys(object, &["op", "name"])?;
            Ok(Line::Checkpoint {
                name: parse_checkpoint_name(object)?,
            })
        }
        "checkpoints" => {
            check_allowed_keys(object, &["op"])?;
            Ok(Line::Checkpoints)
        }
        "rewind" => {
            check_allowed_keys(object, &["op", "name"])?;
            Ok(Line::Rewind {
                name: parse_checkpoint_name(object)?,
            })
        }
        "keep" => {
            check_allowed_keys(
                object,
                &["op", "argv", "dir", "env", "timeout_ms", "writable"],
            )?;
            let writable = match object.get("writable") {
                None => false,
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| "'writable' must be a boolean".to_string())?,
            };
            Ok(Line::Keep {
                command: parse_exec_fields(object)?,
                writable,
            })
        }
        "swarm" => {
            check_allowed_keys(
                object,
                &[
                    "op",
                    "source",
                    "inputs",
                    "timeout_ms",
                    "max_in_flight",
                    "cooldown_ms",
                ],
            )?;
            let source = parse_source_digest(object)?;
            let inputs_val = object
                .get("inputs")
                .ok_or_else(|| "'inputs' is missing".to_string())?;
            let inputs_arr = inputs_val
                .as_array()
                .filter(|items| !items.is_empty())
                .ok_or_else(|| "'inputs' must be a list of one or more strings".to_string())?;
            let inputs = inputs_arr
                .iter()
                .map(|item| item.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| "'inputs' must be a list of one or more strings".to_string())?;
            let timeout = parse_optional_timeout(object)?;
            let max_in_flight = match object.get("max_in_flight") {
                None => None,
                Some(v) => {
                    let cap = v
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|n| *n >= 1)
                        .ok_or_else(|| {
                            "'max_in_flight' must be a whole number of one or more".to_string()
                        })?;
                    Some(cap)
                }
            };
            let cooldown_ms = match object.get("cooldown_ms") {
                None => None,
                Some(v) => {
                    let ms = v
                        .as_u64()
                        .ok_or_else(|| "'cooldown_ms' must be a whole number".to_string())?;
                    Some(ms)
                }
            };
            let wave = match (max_in_flight, cooldown_ms) {
                (None, None) => None,
                (None, Some(_)) => return Err("'cooldown_ms' requires 'max_in_flight'".to_string()),
                (Some(cap), cd) => SwarmWave::new(cap, Duration::from_millis(cd.unwrap_or(0))),
            };
            Ok(Line::Swarm {
                source,
                inputs,
                timeout,
                wave,
            })
        }
        "fork" => {
            check_allowed_keys(object, &["op", "source", "call", "timeout_ms", "priority"])?;
            let source = parse_source_digest(object)?;
            let call = object
                .get("call")
                .and_then(Json::as_str)
                .ok_or_else(|| "'call' must be a string".to_string())?
                .to_string();
            let timeout = parse_optional_timeout(object)?;
            let priority = match object.get("priority") {
                None => ClonePriority::Background,
                Some(v) => match v.as_str() {
                    Some("background") => ClonePriority::Background,
                    Some("utility") => ClonePriority::Utility,
                    _ => return Err("'priority' must be 'background' or 'utility'".to_string()),
                },
            };
            Ok(Line::Fork {
                source,
                call,
                timeout,
                priority,
            })
        }
        "adopt" => {
            check_allowed_keys(object, &["op", "fork", "call"])?;
            let fork = object
                .get("fork")
                .and_then(Json::as_u64)
                .filter(|id| *id >= 1)
                .ok_or_else(|| "'fork' must be a whole number of one or more".to_string())?;
            let call = object
                .get("call")
                .and_then(Json::as_str)
                .ok_or_else(|| "'call' must be a string".to_string())?
                .to_string();
            Ok(Line::Adopt { fork, call })
        }
        "discard_forks" => {
            check_allowed_keys(object, &["op", "forks"])?;
            let arr = object
                .get("forks")
                .and_then(Json::as_array)
                .ok_or_else(|| "'forks' must be a list of fork numbers".to_string())?;
            let forks = arr
                .iter()
                .map(|v| v.as_u64().filter(|id| *id >= 1))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| "'forks' must be a list of fork numbers (1 or more)".to_string())?;
            Ok(Line::DiscardForks { forks })
        }
        other => Err(format!("'{other}' is not a known op")),
    }
}

fn exec_properties() -> Map<String, Json> {
    let mut properties = Map::new();
    for (name, kind, _, description) in FIELDS {
        let mut schema = match kind {
            Kind::Words => {
                json!({"type": "array", "items": {"type": "string"}, "minItems": 1})
            }
            Kind::GuestPath => {
                json!({"type": "string", "pattern": poet_sandbox::GUEST_PATH_PATTERN})
            }
            Kind::Variables => json!({"type": "object",
                "propertyNames": {"pattern": "^[^=]+$"},
                "additionalProperties": {"type": "string"}}),
            Kind::Positive => json!({"type": "integer", "minimum": 1}),
        };
        schema["description"] = json!(description);
        properties.insert(name.to_string(), schema);
    }
    properties
}

/// The schema of a command line, matching [`parse_line`].
pub fn line_schema() -> Json {
    let exec_props = exec_properties();
    let required: Vec<&str> = FIELDS
        .iter()
        .filter(|(_, _, required, _)| *required)
        .map(|(name, ..)| *name)
        .collect();
    let mut keep_props = exec_props.clone();
    keep_props.insert("op".to_string(), json!({"const": "keep"}));
    keep_props.insert(
        "writable".to_string(),
        json!({"type": "boolean", "description": "Give each clone a private writable overlay layer instead of read-only access."}),
    );
    let sha256 = json!({"type": "string", "pattern": "^[0-9a-f]{64}$"});
    let cp_name = json!({"type": "string", "pattern": CHECKPOINT_NAME_PATTERN});
    json!({
        "description": "One line of `vm session`'s standard input: a command to run, a checkpoint/rewind request, or a warm-world keep/swarm/fork/adopt/discard operation.",
        "oneOf": [
            {
                "type": "object",
                "description": "Run a command in the session's guest.",
                "required": required,
                "additionalProperties": false,
                "properties": exec_props,
            },
            {
                "type": "object",
                "description": "Save a named layer checkpoint of /work.",
                "required": ["op", "name"],
                "additionalProperties": false,
                "properties": {
                    "op": {"const": "checkpoint"},
                    "name": cp_name,
                },
            },
            {
                "type": "object",
                "description": "List saved layer checkpoints on the session's copy.",
                "required": ["op"],
                "additionalProperties": false,
                "properties": {
                    "op": {"const": "checkpoints"},
                },
            },
            {
                "type": "object",
                "description": "Rewind /work to a named layer checkpoint, undoing subsequent filesystem writes.",
                "required": ["op", "name"],
                "additionalProperties": false,
                "properties": {
                    "op": {"const": "rewind"},
                    "name": cp_name,
                },
            },
            {
                "type": "object",
                "description": "Run a command until it waits on standard input and keep its warm world for parallel clones.",
                "required": ["op", "argv"],
                "additionalProperties": false,
                "properties": keep_props,
            },
            {
                "type": "object",
                "description": "Fan out parallel clones of a kept warm world, feeding one input per clone, optionally wave-paced.",
                "required": ["op", "source", "inputs"],
                "additionalProperties": false,
                "dependentRequired": {
                    "cooldown_ms": ["max_in_flight"]
                },
                "properties": {
                    "op": {"const": "swarm"},
                    "source": sha256,
                    "inputs": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "timeout_ms": {"type": "integer", "minimum": 1},
                    "max_in_flight": {"type": "integer", "minimum": 1},
                    "cooldown_ms": {"type": "integer", "minimum": 0},
                },
            },
            {
                "type": "object",
                "description": "Start a speculative fork of a kept warm world on a predicted call.",
                "required": ["op", "source", "call"],
                "additionalProperties": false,
                "properties": {
                    "op": {"const": "fork"},
                    "source": sha256,
                    "call": {"type": "string"},
                    "timeout_ms": {"type": "integer", "minimum": 1},
                    "priority": {"enum": ["background", "utility"]},
                },
            },
            {
                "type": "object",
                "description": "Adopt a speculative fork with the real call bytes.",
                "required": ["op", "fork", "call"],
                "additionalProperties": false,
                "properties": {
                    "op": {"const": "adopt"},
                    "fork": {"type": "integer", "minimum": 1},
                    "call": {"type": "string"},
                },
            },
            {
                "type": "object",
                "description": "Discard one or more speculative forks held by the session.",
                "required": ["op", "forks"],
                "additionalProperties": false,
                "properties": {
                    "op": {"const": "discard_forks"},
                    "forks": {"type": "array", "items": {"type": "integer", "minimum": 1}},
                },
            },
        ],
    })
}

/// Turns a stream's pieces into text: UTF-8, invalid bytes replaced, and a character split between
/// two pieces held back until it is whole.
#[derive(Default)]
pub struct Utf8Pieces {
    pending: Vec<u8>,
}

impl Utf8Pieces {
    /// The text of `data` and what was held back before it, without an incomplete last character.
    pub fn push(&mut self, data: &[u8]) -> String {
        self.pending.extend_from_slice(data);
        let mut text = String::new();
        let mut rest: &[u8] = &self.pending;
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    text.push_str(valid);
                    rest = &[];
                    break;
                }
                Err(error) => {
                    let (valid, after) = rest.split_at(error.valid_up_to());
                    text.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match error.error_len() {
                        Some(bad) => {
                            text.push(char::REPLACEMENT_CHARACTER);
                            rest = &after[bad..];
                        }
                        None => {
                            rest = after;
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        text
    }

    /// What is still held back, as text: an incomplete character at the end of the stream.
    pub fn finish(&mut self) -> String {
        let text = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        text
    }
}

/// The event of a piece of output.
pub fn output_event(command: usize, stream: poet_sandbox::Stream, text: &str) -> Json {
    json!({
        "event": "output",
        "command": command,
        "stream": match stream {
            poet_sandbox::Stream::Stdout => "stdout",
            poet_sandbox::Stream::Stderr => "stderr",
        },
        "text": text,
    })
}

/// The event of a line that is not a valid request. The sandbox session goes on.
pub fn refused_event(line: usize, message: &str) -> Json {
    json!({
        "event": "refused",
        "line": line,
        "error": {"code": "usage", "message": message},
    })
}

/// The event of a session operation that returned a recoverable domain error. The session goes on.
pub fn error_event(line: usize, code: &str, message: &str) -> Json {
    json!({
        "event": "error",
        "line": line,
        "error": {"code": code, "message": message},
    })
}

/// The schema of every event `vm session` writes. `finished` is `vm run`'s document with its event.
pub fn events_schema(run_document: Json) -> Json {
    let outcome_schema = run_document["properties"]["outcome"].clone();
    let usage_schema = run_document["properties"]["usage"].clone();
    let receipt_schema = run_document["properties"]["receipt"].clone();
    let signature_schema = run_document["properties"]["signature"].clone();

    let mut finished = run_document;
    finished["required"]
        .as_array_mut()
        .expect("the run document has required fields")
        .retain(|field| field != "outcome");
    finished["properties"]
        .as_object_mut()
        .expect("the run document has properties")
        .remove("outcome");
    finished["required"]
        .as_array_mut()
        .expect("required fields")
        .push(json!("event"));
    finished["properties"]["event"] = json!({"const": "finished"});
    finished["required"]
        .as_array_mut()
        .expect("required fields")
        .push(json!("kept"));
    finished["properties"]["kept"] = json!({"type": ["string", "null"], "pattern": "^[0-9a-f]{32}$",
        "description": "The id of the kept copy, with --keep or --kept; null when the copy was deleted."});
    finished["description"] = json!("The end of input: the changes of every command, the signed receipt (which `receipt verify` reads), and whether the changes were applied.");

    let checkpoint_item = json!({
        "type": "object",
        "required": ["name", "made", "pending"],
        "additionalProperties": false,
        "properties": {
            "name": {"type": "string", "pattern": CHECKPOINT_NAME_PATTERN},
            "made": {"type": "integer", "minimum": 0},
            "pending": {"type": "integer", "minimum": 0},
        },
    });
    let clone_item = json!({
        "oneOf": [
            {
                "type": "object",
                "required": ["index", "input", "outcome", "usage", "changeset", "receipt", "signature"],
                "additionalProperties": false,
                "properties": {
                    "index": {"type": "integer", "minimum": 0},
                    "input": {"type": "string"},
                    "outcome": outcome_schema.clone(),
                    "usage": usage_schema.clone(),
                    "changeset": {"$ref": "#/$defs/changeset"},
                    "receipt": receipt_schema.clone(),
                    "signature": signature_schema.clone(),
                },
            },
            {
                "type": "object",
                "required": ["index", "input", "error"],
                "additionalProperties": false,
                "properties": {
                    "index": {"type": "integer", "minimum": 0},
                    "input": {"type": "string"},
                    "error": {
                        "type": "object",
                        "required": ["code", "message"],
                        "additionalProperties": false,
                        "properties": {
                            "code": {"type": "string"},
                            "message": {"type": "string"},
                        },
                    },
                },
            },
        ]
    });

    json!({
        "description": "One line of `vm session`'s standard output: one JSON object, one event.",
        "oneOf": [
            {"type": "object", "required": ["event", "command", "stream", "text"], "additionalProperties": false,
             "description": "A piece of a command's output, as it came: UTF-8, invalid bytes replaced.",
             "properties": {
                "event": {"const": "output"},
                "command": {"type": "integer", "minimum": 0, "description": "The command's number, from 0, in the order of the lines that were commands."},
                "stream": {"enum": ["stdout", "stderr"]},
                "text": {"type": "string"},
             }},
            {"type": "object", "required": ["event", "command", "exit", "truncated", "policy_line"], "additionalProperties": false,
             "description": "A command ended.",
             "properties": {
                "event": {"const": "exited"},
                "command": {"type": "integer", "minimum": 0},
                "exit": {"description": "How it ended: {code}, {signal}, {timed_out: true}, {not_started: reason}."},
                "truncated": {"type": "boolean", "description": "Whether its output passed the limit a run keeps. The output events still carried all of it."},
                "policy_line": {"type": ["string", "null"], "description": "The policy's hosts line with every host this command refused added; null when it refused none a line can allow."},
             }},
            {"type": "object", "required": ["event", "name", "made", "pending"], "additionalProperties": false,
             "description": "A layer checkpoint was saved.",
             "properties": {
                "event": {"const": "checkpointed"},
                "name": {"type": "string", "pattern": CHECKPOINT_NAME_PATTERN},
                "made": {"type": "integer", "minimum": 0},
                "pending": {"type": "integer", "minimum": 0},
             }},
            {"type": "object", "required": ["event", "checkpoints"], "additionalProperties": false,
             "description": "The checkpoints saved on the session's copy.",
             "properties": {
                "event": {"const": "checkpoints"},
                "checkpoints": {"type": "array", "items": checkpoint_item},
             }},
            {"type": "object", "required": ["event", "name", "made", "pending"], "additionalProperties": false,
             "description": "The session's /work layer was rewound to the named checkpoint.",
             "properties": {
                "event": {"const": "rewound"},
                "name": {"type": "string", "pattern": CHECKPOINT_NAME_PATTERN},
                "made": {"type": "integer", "minimum": 0},
                "pending": {"type": "integer", "minimum": 0},
             }},
            {"type": "object", "required": ["event", "digest", "memory_bytes", "writable"], "additionalProperties": false,
             "description": "A warm world was kept at its standard-input wait for cloning.",
             "properties": {
                "event": {"const": "kept"},
                "digest": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
                "memory_bytes": {"type": "integer", "minimum": 0},
                "writable": {"type": "boolean"},
             }},
            {"type": "object", "required": ["event", "source_digest", "clones"], "additionalProperties": false,
             "description": "A parallel swarm finished.",
             "properties": {
                "event": {"const": "swarm"},
                "source_digest": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
                "clones": {"type": "array", "items": clone_item},
             }},
            {"type": "object", "required": ["event", "fork", "source_digest"], "additionalProperties": false,
             "description": "A speculative fork was started.",
             "properties": {
                "event": {"const": "forked"},
                "fork": {"type": "integer", "minimum": 1},
                "source_digest": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
             }},
            {"type": "object", "required": ["event", "fork", "matched", "reason", "outcome", "usage", "changeset", "receipt", "signature"], "additionalProperties": false,
             "description": "A speculative fork was adopted or missed.",
             "properties": {
                "event": {"const": "adopted"},
                "fork": {"type": "integer", "minimum": 1},
                "matched": {"type": "boolean"},
                "reason": {"enum": ["call", "stale", null]},
                "outcome": {"oneOf": [outcome_schema, {"type": "null"}]},
                "usage": {"oneOf": [usage_schema, {"type": "null"}]},
                "changeset": {"oneOf": [{"$ref": "#/$defs/changeset"}, {"type": "null"}]},
                "receipt": {"oneOf": [receipt_schema, {"type": "null"}]},
                "signature": {"oneOf": [signature_schema, {"type": "null"}]},
             }},
            {"type": "object", "required": ["event", "forks"], "additionalProperties": false,
             "description": "Speculative forks were discarded.",
             "properties": {
                "event": {"const": "forks_discarded"},
                "forks": {"type": "array", "items": {"type": "integer", "minimum": 1}},
             }},
            {"type": "object", "required": ["event", "line", "error"], "additionalProperties": false,
             "description": "A line that is not a valid request; nothing ran, and the sandbox session goes on.",
             "properties": {
                "event": {"const": "refused"},
                "line": {"type": "integer", "minimum": 1, "description": "The line's number, from 1."},
                "error": {"type": "object", "required": ["code", "message"], "additionalProperties": false,
                    "properties": {"code": {"const": "usage"}, "message": {"type": "string"}}},
             }},
            {"type": "object", "required": ["event", "line", "error"], "additionalProperties": false,
             "description": "A session operation failed with a recoverable error; the sandbox session goes on.",
             "properties": {
                "event": {"const": "error"},
                "line": {"type": "integer", "minimum": 1, "description": "The line's number, from 1."},
                "error": {"type": "object", "required": ["code", "message"], "additionalProperties": false,
                    "properties": {"code": {"type": "string"}, "message": {"type": "string"}}},
             }},
            finished,
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_is_read_with_each_field() {
        let line = parse_line(
            r#"{"argv":["make","test"],"dir":"/work/src","env":{"CI":"1"},"timeout_ms":500}"#,
        )
        .unwrap();
        assert_eq!(
            line,
            Line::Exec(ExecLine {
                argv: vec!["make".into(), "test".into()],
                dir: Some("/work/src".into()),
                env: vec![("CI".into(), "1".into())],
                timeout: Some(Duration::from_millis(500)),
            })
        );
    }

    /// Lines the parser and the schema both accept, and lines both refuse.
    const ACCEPTED: &[&str] = &[
        r#"{"argv":["true"]}"#,
        r#"{"argv":["sh","-c","echo hi"],"dir":"/work"}"#,
        r#"{"argv":["x"],"env":{},"timeout_ms":1}"#,
        r#"{"argv":["x"],"env":{"A":"b","PATH":"/bin"}}"#,
        r#"{"op":"checkpoint","name":"before-edit"}"#,
        r#"{"op":"checkpoints"}"#,
        r#"{"op":"rewind","name":"before-edit"}"#,
        r#"{"op":"keep","argv":["sh","-c","read x"]}"#,
        r#"{"op":"keep","argv":["sh","-c","read x"],"writable":true,"timeout_ms":5000}"#,
        r#"{"op":"swarm","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","inputs":["a","b"]}"#,
        r#"{"op":"swarm","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","inputs":["a","b"],"max_in_flight":2,"cooldown_ms":4}"#,
        r#"{"op":"swarm","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","inputs":["a"],"max_in_flight":1}"#,
        r#"{"op":"fork","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","call":"a","priority":"utility"}"#,
        r#"{"op":"adopt","fork":1,"call":"a"}"#,
        r#"{"op":"discard_forks","forks":[1,2]}"#,
        r#"{"op":"discard_forks","forks":[]}"#,
    ];
    const REFUSED: &[&str] = &[
        r#"{}"#,
        r#"{"argv":[]}"#,
        r#"{"argv":"true"}"#,
        r#"{"argv":[1]}"#,
        r#"{"argv":["x"],"dir":"work"}"#,
        r#"{"argv":["x"],"dir":"/work/../etc"}"#,
        r#"{"argv":["x"],"dir":"/a b"}"#,
        r#"{"argv":["x"],"env":{"A=B":"c"}}"#,
        r#"{"argv":["x"],"env":{"A":1}}"#,
        r#"{"argv":["x"],"timeout_ms":0}"#,
        r#"{"argv":["x"],"timeout_ms":1.5}"#,
        r#"{"argv":["x"],"timeout_ms":-1}"#,
        r#"{"argv":["x"],"other":1}"#,
        r#"{"op":"unknown"}"#,
        r#"{"op":"checkpoint","name":".."}"#,
        r#"{"op":"checkpoint","name":"a/b"}"#,
        r#"{"op":"rewind"}"#,
        r#"{"op":"swarm","source":"short","inputs":["a"]}"#,
        r#"{"op":"swarm","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","inputs":[]}"#,
        r#"{"op":"swarm","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","inputs":["a"],"max_in_flight":0}"#,
        r#"{"op":"swarm","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","inputs":["a"],"cooldown_ms":4}"#,
        r#"{"op":"swarm","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","inputs":["a"],"max_in_flight":2,"cooldown_ms":-1}"#,
        r#"{"op":"fork","source":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","call":"a","priority":"fast"}"#,
        r#"{"op":"adopt","fork":0,"call":"a"}"#,
        r#"{"op":"discard_forks","forks":[0]}"#,
        r#"["true"]"#,
    ];

    #[test]
    fn the_parser_accepts_and_refuses_the_examples() {
        for line in ACCEPTED {
            assert!(parse_line(line).is_ok(), "{line}");
        }
        for line in REFUSED {
            assert!(parse_line(line).is_err(), "{line}");
        }
        assert!(parse_line("not json").is_err());
    }

    /// The schema accepts what the parser accepts, and refuses what it refuses.
    #[test]
    fn the_schema_and_the_parser_agree() {
        let schema = line_schema();
        let validator = jsonschema::validator_for(&schema).expect("a valid schema");
        for line in ACCEPTED.iter().chain(REFUSED) {
            let value: Json = serde_json::from_str(line).unwrap();
            assert_eq!(
                validator.is_valid(&value),
                parse_line(line).is_ok(),
                "{line}"
            );
        }
    }

    #[test]
    fn a_character_split_between_pieces_is_held_back_until_whole() {
        let mut pieces = Utf8Pieces::default();
        let text = "żółw";
        let bytes = text.as_bytes();
        let mut out = pieces.push(&bytes[..1]);
        assert_eq!(out, "");
        out += &pieces.push(&bytes[1..4]);
        out += &pieces.push(&bytes[4..]);
        out += &pieces.finish();
        assert_eq!(out, text);
    }

    #[test]
    fn invalid_bytes_are_replaced_and_an_unfinished_end_is_given_at_finish() {
        let mut pieces = Utf8Pieces::default();
        assert_eq!(pieces.push(b"a\xffb\xc5"), "a\u{fffd}b");
        assert_eq!(pieces.finish(), "\u{fffd}");
    }
}

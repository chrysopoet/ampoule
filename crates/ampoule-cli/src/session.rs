//! The lines of `ampoule vm session` (ADR 0024): the command line it reads, checked against one table
//! of fields that also makes its schema, and the events it writes.
//!
//! `vm session` runs only on Unix (ADR 0005), so elsewhere only the schema is used; the parser and
//! its tests are kept on every system so the schema stays checked there too.
#![cfg_attr(not(unix), allow(dead_code))]

use std::ffi::OsString;
use std::time::Duration;

use serde_json::{json, Map, Value as Json};

/// The kind of value a field takes.
#[derive(Clone, Copy)]
enum Kind {
    /// A list of one or more strings.
    Words,
    /// A guest path, as a grant's (`ampoule_sandbox::is_guest_path`).
    GuestPath,
    /// An object of strings, each name non-empty and without `=`.
    Variables,
    /// A whole number of one or more.
    Positive,
}

/// The fields of a command line: its name, its kind, whether it is required, and what it is. The
/// parser checks these and only these, and the schema is made from them.
const FIELDS: &[(&str, Kind, bool, &str)] = &[
    ("argv", Kind::Words, true, "The program and its arguments, started with no shell."),
    ("dir", Kind::GuestPath, false, "The folder of the guest to start in; /work, the copy of the project, when absent."),
    ("env", Kind::Variables, false, "Variables to set, on top of the guest's."),
    ("timeout_ms", Kind::Positive, false, "The command's time limit, in milliseconds. At the limit it is stopped in the guest, and the sandbox session goes on."),
];

/// One command of a sandbox session, as its line gave it.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub argv: Vec<OsString>,
    pub dir: Option<String>,
    pub env: Vec<(OsString, OsString)>,
    pub timeout: Option<Duration>,
}

/// Reads one line. The message of an error says what is wrong with it, for the `refused` event.
pub fn parse_line(text: &str) -> Result<Line, String> {
    let value: Json = serde_json::from_str(text).map_err(|error| format!("not JSON ({error})"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "not a JSON object".to_string())?;
    if let Some(unknown) = object
        .keys()
        .find(|key| !FIELDS.iter().any(|(name, ..)| name == key))
    {
        return Err(format!("'{unknown}' is not a field"));
    }
    let mut line = Line {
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
                    .filter(|path| ampoule_sandbox::is_guest_path(path))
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

/// The schema of a command line, made from [`FIELDS`].
pub fn line_schema() -> Json {
    let mut properties = Map::new();
    for (name, kind, _, description) in FIELDS {
        let mut schema = match kind {
            Kind::Words => {
                json!({"type": "array", "items": {"type": "string"}, "minItems": 1})
            }
            Kind::GuestPath => {
                json!({"type": "string", "pattern": ampoule_sandbox::GUEST_PATH_PATTERN})
            }
            Kind::Variables => json!({"type": "object",
                "propertyNames": {"pattern": "^[^=]+$"},
                "additionalProperties": {"type": "string"}}),
            Kind::Positive => json!({"type": "integer", "minimum": 1}),
        };
        schema["description"] = json!(description);
        properties.insert(name.to_string(), schema);
    }
    let required: Vec<&str> = FIELDS
        .iter()
        .filter(|(_, _, required, _)| *required)
        .map(|(name, ..)| *name)
        .collect();
    json!({
        "type": "object",
        "description": "One line of `vm session`'s standard input: one command, as one JSON object.",
        "required": required,
        "additionalProperties": false,
        "properties": properties,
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
pub fn output_event(command: usize, stream: ampoule_sandbox::Stream, text: &str) -> Json {
    json!({
        "event": "output",
        "command": command,
        "stream": match stream {
            ampoule_sandbox::Stream::Stdout => "stdout",
            ampoule_sandbox::Stream::Stderr => "stderr",
        },
        "text": text,
    })
}

/// The event of a line that is not a command. The sandbox session goes on.
pub fn refused_event(line: usize, message: &str) -> Json {
    json!({
        "event": "refused",
        "line": line,
        "error": {"code": "usage", "message": message},
    })
}

/// The schema of every event `vm session` writes. `finished` is `vm run`'s document with its event.
pub fn events_schema(run_document: Json) -> Json {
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
        "description": "The id of the kept copy, with --keep or --kept (ADR 0053); null when the copy was discarded."});
    finished["description"] = json!("The end of input: the changes of every command, the signed receipt (which `receipt verify` reads), and whether the changes were applied.");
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
                "policy_line": {"type": ["string", "null"], "description": "The policy's hosts line with every host this command refused added; null when it refused none a line can allow (ADR 0028)."},
                "sync": {"type": "object", "required": ["taken", "published", "conflicts"], "additionalProperties": false,
                    "description": "With --sync (ADR 0053): what was taken from the parent before the command, what it published after, and the paths both changed, left in the fork and never written over. When there is a conflict, nothing was published.",
                    "properties": {
                        "taken": {"$ref": "#/$defs/changeset"},
                        "published": {"$ref": "#/$defs/changeset"},
                        "conflicts": {"type": "array", "items": {"type": "string"}}
                    }},
             }},
            {"type": "object", "required": ["event", "line", "error"], "additionalProperties": false,
             "description": "A line that is not a command; nothing ran, and the sandbox session goes on.",
             "properties": {
                "event": {"const": "refused"},
                "line": {"type": "integer", "minimum": 1, "description": "The line's number, from 1."},
                "error": {"type": "object", "required": ["code", "message"], "additionalProperties": false,
                    "properties": {"code": {"const": "usage"}, "message": {"type": "string"}}},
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
            Line {
                argv: vec!["make".into(), "test".into()],
                dir: Some("/work/src".into()),
                env: vec![("CI".into(), "1".into())],
                timeout: Some(Duration::from_millis(500)),
            }
        );
    }

    /// Lines the parser and the schema both accept, and lines both refuse.
    const ACCEPTED: &[&str] = &[
        r#"{"argv":["true"]}"#,
        r#"{"argv":["sh","-c","echo hi"],"dir":"/work"}"#,
        r#"{"argv":["x"],"env":{},"timeout_ms":1}"#,
        r#"{"argv":["x"],"env":{"A":"b","PATH":"/bin"}}"#,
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

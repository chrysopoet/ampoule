//! End-to-end tests of the `ampoule` command: the real binary and real programs. Each checks the
//! exit code, the output streams, and the `--json` shape, which is validated against the schema the
//! command prints. The programs are shell scripts, so these run on Unix.

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value as Json;

fn ampoule(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ampoule"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn schema() -> Json {
    let output = ampoule(&["schema"]);
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).expect("schema is JSON")
}

/// Checks a JSON value against the schema of one output, as `ampoule schema` describes it.
fn assert_matches(output_name: &str, value: &Json) {
    let mut document = schema();
    let defs = document["$defs"].take();
    let mut one = document["outputs"][output_name].take();
    assert!(!one.is_null(), "no schema for output '{output_name}'");
    one["$defs"] = defs;
    let validator = jsonschema::validator_for(&one).expect("a valid schema");
    let problems: Vec<String> = validator
        .iter_errors(value)
        .map(|e| e.to_string())
        .collect();
    assert!(
        problems.is_empty(),
        "{output_name} does not match its schema: {problems:?}\n{value:#}"
    );
}

/// The JSON error on standard error, checked against its schema, and its code.
fn json_error(output: &Output, exit: i32) -> String {
    assert_eq!(output.status.code(), Some(exit), "{}", stderr(output));
    assert!(
        output.stdout.is_empty(),
        "an error prints nothing on standard output"
    );
    let value: Json = serde_json::from_str(stderr(output).trim()).expect("a JSON error");
    assert_matches("error", &value);
    value["error"]["code"].as_str().unwrap().to_string()
}

#[cfg(unix)]
mod runs {
    use super::*;

    /// The report of a `run` with `--json`, checked against its schema.
    fn report(args: &[&str]) -> (Json, Output) {
        let output = ampoule(args);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("JSON on standard output");
        assert_matches("run", &value);
        (value, output)
    }

    #[test]
    fn a_program_that_fails_is_reported_and_ampoule_succeeds() {
        let (value, _) = report(&["run", "--json", "--", "sh", "-c", "exit 3"]);
        assert_eq!(value["exit_code"], 3);
        assert_eq!(value["timed_out"], false);
        assert!(value["peak_memory_bytes"].as_u64().unwrap() > 0);
    }

    #[test]
    fn a_program_past_its_limit_is_stopped() {
        let (value, _) = report(&["--json", "run", "--timeout", "200ms", "--", "sleep", "30"]);
        assert_eq!(value["timed_out"], true);
        assert_eq!(value["exit_code"], Json::Null);
        assert!(value["elapsed_ms"].as_f64().unwrap() < 20_000.0);
    }

    #[test]
    fn with_json_the_programs_output_goes_to_standard_error() {
        let (value, output) = report(&["run", "--json", "--", "sh", "-c", "printf hello"]);
        assert_eq!(value["exit_code"], 0);
        assert!(stderr(&output).contains("hello"), "{}", stderr(&output));
        assert!(!stdout(&output).contains("hello"));
    }

    #[test]
    fn without_json_the_programs_output_is_ours_and_the_report_is_on_standard_error() {
        let output = ampoule(&["run", "--", "sh", "-c", "printf hello"]);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stdout(&output), "hello");
        let report = stderr(&output);
        assert!(report.starts_with("ampoule: exit code 0"), "{report}");
        assert!(report.contains("peak memory"), "{report}");
    }

    #[test]
    fn a_missing_program_is_its_own_error() {
        let output = ampoule(&["run", "--json", "--", "ampoule-no-such-program-here"]);
        assert_eq!(json_error(&output, 1), "program_not_found");
        let text = ampoule(&["run", "--", "ampoule-no-such-program-here"]);
        assert!(
            stderr(&text).starts_with("ampoule: the program was not found"),
            "{}",
            stderr(&text)
        );
    }

    #[test]
    fn a_program_that_is_not_executable_is_its_own_error() {
        let dir = std::env::temp_dir().join(format!("ampoule-cli-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("script");
        fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
        let output = ampoule(&["run", "--json", "--", file.to_str().unwrap()]);
        assert_eq!(json_error(&output, 1), "program_not_allowed");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_wrong_time_limit_is_a_usage_error_in_json_too() {
    let output = ampoule(&["--json", "run", "--timeout", "10", "--", "x"]);
    assert_eq!(json_error(&output, 2), "usage");
    let text = ampoule(&["run", "--timeout", "10", "--", "x"]);
    assert_eq!(text.status.code(), Some(2));
    assert!(stderr(&text).starts_with("ampoule: "), "{}", stderr(&text));
}

#[test]
fn a_run_without_a_program_is_a_usage_error() {
    let output = ampoule(&["--json", "run"]);
    assert_eq!(json_error(&output, 2), "usage");
}

#[test]
fn help_and_version_go_to_standard_output() {
    let help = ampoule(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(stdout(&help).contains("Start here:"));
    let version = ampoule(&["--version"]);
    assert_eq!(version.status.code(), Some(0));
    assert!(stdout(&version).starts_with("ampoule "));
}

#[test]
fn the_schema_lists_every_error_code_and_matches_its_snapshot() {
    let document = schema();
    let snapshot = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/schema.json");
    let text = format!("{}\n", serde_json::to_string_pretty(&document).unwrap());
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        fs::write(&snapshot, &text).unwrap();
    }
    let stored = fs::read_to_string(&snapshot)
        .expect("a stored snapshot; run with UPDATE_SNAPSHOTS=1 to write it");
    assert_eq!(
        text, stored,
        "the schema changed; if intended, run with UPDATE_SNAPSHOTS=1"
    );
    for output in ["run", "error"] {
        assert!(
            !document["outputs"][output].is_null(),
            "no schema for {output}"
        );
    }
    let codes = document["$defs"]["error"]["properties"]["error"]["properties"]["code"]["enum"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(codes, 6);
}

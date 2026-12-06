//! The maintainer tool's command line, run as a program: exit codes, streams and the JSON shape.
//! Nothing here reaches the network.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ampoule-toolchain-catalog"))
        .args(args)
        .output()
        .expect("the tool starts")
}

fn schema() -> serde_json::Value {
    let out = run(&["--schema"]);
    assert_eq!(out.status.code(), Some(0));
    serde_json::from_slice(&out.stdout).expect("the schema is JSON")
}

#[test]
fn the_schema_is_printed_as_json_on_standard_output() {
    let schema = schema();
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert!(jsonschema::validator_for(&schema).is_ok());
}

#[test]
fn a_usage_error_is_one_line_on_standard_error_with_exit_2() {
    let out = run(&["node"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.starts_with("ampoule-toolchain-catalog: "));
    assert_eq!(text.lines().count(), 1);
}

#[test]
fn a_usage_error_with_json_is_a_json_error_on_standard_output() {
    for args in [
        &["--json"][..],
        &["node", "--json"],
        &["--json", "a", "b", "c", "d"],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stderr.is_empty(), "{args:?}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
        assert_eq!(json["error"]["code"], "usage");
        assert!(jsonschema::validator_for(&schema())
            .unwrap()
            .is_valid(&json));
    }
}

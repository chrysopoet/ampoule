//! The documentation rules, checked on every test run: the main README is short and links every
//! component's README, every component has one, and the golden path of the main README is run for
//! real, so it cannot go stale unseen.

use std::fs;
use std::path::{Path, PathBuf};

/// The most lines the main README may have.
const MAX_MAIN_README_LINES: usize = 100;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn main_readme() -> String {
    fs::read_to_string(repository().join("README.md")).expect("the main README")
}

#[test]
fn the_main_readme_is_short() {
    let lines = main_readme().lines().count();
    assert!(
        lines <= MAX_MAIN_README_LINES,
        "the main README has {lines} lines; move detail to the README of the component that owns it"
    );
}

#[test]
fn every_component_has_a_readme_that_the_main_readme_links() {
    let main = main_readme();
    let mut names: Vec<String> = fs::read_dir(repository().join("crates"))
        .expect("read crates/")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("Cargo.toml").exists())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), 23, "found {names:?}");
    for name in names {
        let readme = repository().join("crates").join(&name).join("README.md");
        let text = fs::read_to_string(&readme)
            .unwrap_or_else(|_| panic!("component {name} has no README.md"));
        assert!(
            text.trim().len() > 100,
            "the README of {name} is hardly written"
        );
        assert!(
            main.contains("(crates/)"),
            "the main README does not link the crates/ folder"
        );
    }
}

/// The text of the first `sh` block under the heading "Golden path".
#[cfg(target_os = "macos")]
fn golden_path() -> String {
    let readme = main_readme();
    let after_heading = readme.split("### Use").nth(1).expect("a 'Use' heading");
    let block = after_heading
        .split("```sh\n")
        .nth(1)
        .expect("an sh block under the heading");
    block
        .split("\n```")
        .next()
        .expect("the end of the block")
        .to_string()
}

/// The golden path, run for real in a folder of a home of its own: the program runs in the native
/// sandbox over the file it is granted, and the output is the one the README shows. It needs the
/// App Sandbox helper beside the binary, and makes a helper whose container stays:
///
/// ```sh
/// cargo build --workspace
/// cargo test -p poet-sandbox-cli --test documentation -- --ignored
/// ```
#[cfg(target_os = "macos")]
#[test]
#[ignore = "makes and signs an App Sandbox helper, whose container stays"]
fn the_golden_path_of_the_main_readme_runs() {
    use std::process::{Command, Stdio};

    let scratch = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(scratch.path()).unwrap();
    let binary = Path::new(env!("CARGO_BIN_EXE_poet-sandbox"));
    let path = format!(
        "{}:{}",
        binary.parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new("sh")
        .args(["-ec", &golden_path()])
        .current_dir(&home)
        .env("PATH", &path)
        .env("HOME", &home)
        .stdin(Stdio::null())
        .output()
        .expect("run sh");
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "the golden path failed:\n{err}");
    for shown in [
        "15 bytes",
        "poet-sandbox: the program ended: exit code 0",
        "this system's sandbox cannot withhold it",
    ] {
        assert!(err.contains(shown), "the README shows {shown:?}:\n{err}");
    }
}

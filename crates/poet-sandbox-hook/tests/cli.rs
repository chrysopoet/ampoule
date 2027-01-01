use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use poet_sandbox_hook::Error;
use serde_json::{json, Value};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_poet-sandbox-hook"))
}

fn init_git_repo(dir: &Path) {
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "test@example.com"],
        &["config", "user.name", "Test"],
    ] {
        let s = Command::new("git")
            .current_dir(dir)
            .args(args)
            .status()
            .expect("git");
        assert!(s.success());
    }
    fs::write(dir.join("README.md"), "hello\n").unwrap();
    let s = Command::new("git")
        .current_dir(dir)
        .args(["add", "README.md"])
        .status()
        .unwrap();
    assert!(s.success());
    let s = Command::new("git")
        .current_dir(dir)
        .args(["commit", "-q", "-m", "init"])
        .status()
        .unwrap();
    assert!(s.success());
}

fn write_fake_sandbox(dir: &Path, exit_code: i32) -> PathBuf {
    let script = dir.join("fake-poet-sandbox");
    let body = format!(
        r#"#!/bin/sh
set -eu
if [ "$1" = "--json" ]; then shift; fi
case "$1 $2" in
  "policy path")
    printf '{{"path":"/fake/policy.toml","exists":false}}\n'
    ;;
  "seed list")
    printf '{{"seeds":[]}}\n'
    ;;
  "vm session")
    read -r _line
    printf '{{"event":"output","command":0,"stream":"stdout","text":"ok from fake vm\\n"}}\n'
    printf '{{"event":"exited","command":0,"exit":{{"code":{exit_code}}}}}\n'
    printf '{{"event":"finished","applied":false,"kept":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","policy_line":null,"changeset":{{"added":[{{"path":"out.txt","kind":"file"}}],"changed":[],"deleted":[]}},"receipt":{{"ignored":{{"added":0,"changed":0,"deleted":0}}}},"signature":{{"alg":"hybrid"}}}}\n'
    ;;
  "kept patch")
    printf 'diff --git a/out.txt b/out.txt\n--- /dev/null\n+++ b/out.txt\n@@ -0,0 +1 @@\n+hello\n'
    ;;
  "kept delete")
    printf '{{"deleted":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}\n'
    ;;
  *)
    printf '{{"error":{{"code":"usage","message":"unexpected args"}}}}\n'
    exit 2
    ;;
esac
"#
    );
    fs::write(&script, body).unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    script
}

fn load_schema() -> Value {
    let out = Command::new(bin()).arg("schema").output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn schema_covers_every_error_code_and_is_valid_json_schema() {
    let doc = load_schema();
    let codes = doc["outputs"]["error"]["properties"]["error"]["properties"]["code"]["enum"]
        .as_array()
        .unwrap();
    for example in Error::examples() {
        assert!(
            codes.iter().any(|c| c.as_str() == Some(example.code())),
            "missing code {}",
            example.code()
        );
    }
    for key in ["hook", "run", "install", "error"] {
        jsonschema::validator_for(&doc["outputs"][key])
            .unwrap_or_else(|e| panic!("invalid output schema `{key}`: {e}"));
    }
}

#[test]
fn hook_claims_compound_commands_and_falls_back_to_then() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);
    let fake_sandbox = write_fake_sandbox(tmp.path(), 0);

    // Config in .poet-sandbox/hook.toml
    fs::create_dir_all(repo.join(".poet-sandbox")).unwrap();
    fs::write(
        repo.join(".poet-sandbox/hook.toml"),
        "commands = [\"cargo\"]\nexclude = [\"cargo publish\"]\n",
    )
    .unwrap();

    let payload = json!({
        "tool_name": "Bash",
        "cwd": repo.canonicalize().unwrap().display().to_string(),
        "tool_input": {"command": "cd . && cargo test | head -n 5"}
    })
    .to_string();
    let mut child = Command::new(bin())
        .arg("hook")
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .env("POET_SANDBOX_PROJECT_DIR", &repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    let schema = load_schema();
    jsonschema::validate(&schema["outputs"]["hook"], &answer).unwrap();
    let rewritten = answer["hookSpecificOutput"]["updatedInput"]["command"]
        .as_str()
        .unwrap();
    assert!(
        rewritten.contains("cargo test | head -n 5"),
        "unexpected rewrite: {rewritten}"
    );

    // Excluded command passes to --then.
    let excluded = json!({
        "tool_name": "Bash",
        "cwd": repo.canonicalize().unwrap().display().to_string(),
        "tool_input": {"command": "cargo publish"}
    })
    .to_string();
    let mut child = Command::new(bin())
        .args(["hook", "--then", "sh", "-c", "echo passed-through"])
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .env("POET_SANDBOX_PROJECT_DIR", &repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(excluded.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "passed-through"
    );
}

#[test]
fn camel_case_hook_claims_with_default_config_and_allows_unclaimed_with_empty_json() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let sub = repo.join("sub");
    fs::create_dir_all(&sub).unwrap();
    init_git_repo(&repo);
    let fake_sandbox = write_fake_sandbox(tmp.path(), 0);
    let default_cfg = tmp.path().join("default-hook.toml");
    fs::write(&default_cfg, "commands = [\"cargo test\"]\n").unwrap();

    let payload = json!({
        "hookEventName": "PreToolUse",
        "cwd": sub.canonicalize().unwrap().display().to_string(),
        "toolCall": {
            "id": "call_1",
            "name": "run_command",
            "args": {"CommandLine": "cargo test --quiet"}
        }
    })
    .to_string();
    let mut child = Command::new(bin())
        .args(["hook", "--default-config", default_cfg.to_str().unwrap()])
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    let schema = load_schema();
    jsonschema::validate(&schema["outputs"]["hook"], &answer).unwrap();
    assert_eq!(answer["decision"], "allow");
    assert!(answer["overwrite"]["CommandLine"]
        .as_str()
        .unwrap()
        .contains("cargo test --quiet"));

    // Unclaimed command returns `{}` so strict protojson parsers accept it cleanly.
    let unclaimed = json!({
        "hookEventName": "PreToolUse",
        "cwd": sub.canonicalize().unwrap().display().to_string(),
        "toolCall": {
            "id": "call_2",
            "name": "run_command",
            "args": {"CommandLine": "git status"}
        }
    })
    .to_string();
    let mut child = Command::new(bin())
        .args(["hook", "--default-config", default_cfg.to_str().unwrap()])
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(unclaimed.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "{}");
}

#[test]
fn run_json_produces_schema_valid_report_and_patch() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);
    let fake_sandbox = write_fake_sandbox(tmp.path(), 0);

    let out = Command::new(bin())
        .args([
            "run",
            "--dir",
            repo.to_str().unwrap(),
            "--no-seed",
            "--no-condense",
            "--json",
            "--",
            "echo hi && true",
        ])
        .env("HOME", tmp.path())
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .env("POET_SANDBOX_HOOK_FILTER", "off")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let schema = load_schema();
    jsonschema::validate(&schema["outputs"]["run"], &report).unwrap();
    let patch_path = PathBuf::from(report["patch"].as_str().unwrap());
    assert!(patch_path.is_file());
    assert!(fs::read_to_string(&patch_path).unwrap().contains("+hello"));
}

#[test]
fn install_and_uninstall_round_trip_and_match_schema() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let settings = project.join(".agent/settings.json");
    let schema = load_schema();

    // Dry-run does not create files.
    let dry = Command::new(bin())
        .args([
            "install",
            "--project",
            project.to_str().unwrap(),
            "--settings",
            settings.to_str().unwrap(),
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(dry.status.success());
    let dry_json: Value = serde_json::from_slice(&dry.stdout).unwrap();
    jsonschema::validate(&schema["outputs"]["install"], &dry_json).unwrap();
    assert_eq!(dry_json["dry_run"], true);
    assert!(!settings.exists());

    // Live install writes settings and default .poet-sandbox/hook.toml.
    let live = Command::new(bin())
        .args([
            "install",
            "--project",
            project.to_str().unwrap(),
            "--settings",
            settings.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(live.status.success());
    let live_json: Value = serde_json::from_slice(&live.stdout).unwrap();
    jsonschema::validate(&schema["outputs"]["install"], &live_json).unwrap();
    assert!(settings.is_file());
    assert!(project.join(".poet-sandbox/hook.toml").is_file());

    // Uninstall removes the hook entry cleanly.
    let removed = Command::new(bin())
        .args([
            "uninstall",
            "--project",
            project.to_str().unwrap(),
            "--settings",
            settings.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(removed.status.success());
    let rem_json: Value = serde_json::from_slice(&removed.stdout).unwrap();
    jsonschema::validate(&schema["outputs"]["install"], &rem_json).unwrap();
    assert_eq!(rem_json["installed"], false);
    assert_eq!(rem_json["settings_changed"], true);
}

#[test]
fn mcp_subcommand_serves_initialize_and_status_over_stdio() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);
    let fake_sandbox = write_fake_sandbox(tmp.path(), 0);

    let mut child = Command::new(bin())
        .args(["mcp", "--dir", repo.to_str().unwrap(), "--no-seed"])
        .env("HOME", tmp.path())
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .env("POET_SANDBOX_HOOK_FILTER", "off")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"sandbox_status","arguments":{}}})
        )
        .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0]["result"]["serverInfo"]["name"],
        "poet-sandbox-hook"
    );
    assert_eq!(
        lines[1]["result"]["structuredContent"]["policy"]["state"],
        "absent"
    );
}

#[test]
fn hook_and_run_resolve_leading_cd_into_nested_git_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().join("parent");
    let child = parent.join("repos").join("child");
    fs::create_dir_all(&child).unwrap();
    init_git_repo(&parent);
    init_git_repo(&child);
    let canon_child = fs::canonicalize(&child).unwrap();
    let default_cfg = tmp.path().join("default.toml");
    fs::write(
        &default_cfg,
        "commands = [\"cargo test\", \"cargo clippy\"]\n",
    )
    .unwrap();

    // Fake poet-sandbox records `--workspace` and the command line sent to `vm session`.
    let log_file = tmp.path().join("poet-sandbox-args.log");
    let fake_sandbox = tmp.path().join("fake-poet-sandbox-log");
    fs::write(
        &fake_sandbox,
        format!(
            r#"#!/bin/sh
set -eu
if [ "$1" = "--json" ]; then shift; fi
case "$1 $2" in
  "policy path")
    printf '{{"path":"/fake/policy.toml","exists":false}}\n'
    ;;
  "seed list")
    printf '{{"seeds":[]}}\n'
    ;;
  "vm session")
    printf 'ARGS:%s\n' "$*" >> '{}'
    read -r line
    printf 'LINE:%s\n' "$line" >> '{}'
    printf '{{"event":"output","command":0,"stream":"stdout","text":"ok\\n"}}\n'
    printf '{{"event":"exited","command":0,"exit":{{"code":0}}}}\n'
    printf '{{"event":"finished","applied":false,"kept":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","policy_line":null,"changeset":{{"added":[],"changed":[],"deleted":[]}},"receipt":{{"ignored":{{"added":0,"changed":0,"deleted":0}}}},"signature":{{"alg":"hybrid"}}}}\n'
    ;;
  "kept delete")
    printf '{{"deleted":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}\n'
    ;;
  *)
    printf '{{"error":{{"code":"usage","message":"unexpected args"}}}}\n'
    exit 2
    ;;
esac
"#,
            log_file.display(),
            log_file.display()
        ),
    )
    .unwrap();
    let mut perms = fs::metadata(&fake_sandbox).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fake_sandbox, perms).unwrap();

    // 1. Standard hook payload with absolute host path `cd <child> && cargo test`.
    let payload = json!({
        "tool_name": "Bash",
        "cwd": parent.to_str().unwrap(),
        "tool_input": {
            "command": format!("cd {} && cargo test --offline", child.display())
        }
    });
    let mut hook_cmd = Command::new(bin())
        .args(["hook", "--default-config", default_cfg.to_str().unwrap()])
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    hook_cmd
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = hook_cmd.wait_with_output().unwrap();
    assert!(out.status.success());
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rewritten = answer["hookSpecificOutput"]["updatedInput"]["command"]
        .as_str()
        .unwrap();
    assert!(
        rewritten.contains(&format!("--dir '{}'", canon_child.display())),
        "expected resolved --dir in `{rewritten}`"
    );
    assert!(
        rewritten.ends_with(" -- 'cargo test --offline'"),
        "expected stripped cd in `{rewritten}`"
    );

    // 2. Direct `poet-sandbox-hook run` with relative `cd repos/child && cargo test && cargo clippy`.
    let run_out = Command::new(bin())
        .args([
            "run",
            "--dir",
            parent.to_str().unwrap(),
            "--no-seed",
            "--no-condense",
            "--json",
            "--",
            "cd repos/child && cargo test && cargo clippy",
        ])
        .env("HOME", tmp.path())
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let logged = fs::read_to_string(&log_file).unwrap();
    assert!(
        logged.contains(&format!("--workspace {}", canon_child.display())),
        "expected nested repo workspace in log:\n{logged}"
    );
    assert!(
        logged.contains(r#""argv":["sh","-c","cargo test && cargo clippy"]"#),
        "expected stripped cd command in log:\n{logged}"
    );
}

#[test]
fn hook_and_run_resolve_manifest_path_into_nested_git_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().join("parent");
    let child = parent.join("repos").join("child");
    fs::create_dir_all(&child).unwrap();
    init_git_repo(&parent);
    init_git_repo(&child);
    let canon_child = fs::canonicalize(&child).unwrap();
    let default_cfg = tmp.path().join("default.toml");
    fs::write(&default_cfg, "commands = [\"cargo test\"]\n").unwrap();

    let log_file = tmp.path().join("poet-sandbox-manifest.log");
    let fake_sandbox = tmp.path().join("fake-poet-sandbox-manifest");
    fs::write(
        &fake_sandbox,
        format!(
            r#"#!/bin/sh
set -eu
if [ "$1" = "--json" ]; then shift; fi
case "$1 $2" in
  "policy path")
    printf '{{"path":"/fake/policy.toml","exists":false}}\n'
    ;;
  "seed list")
    printf '{{"seeds":[]}}\n'
    ;;
  "vm session")
    printf 'ARGS:%s\n' "$*" >> '{}'
    read -r line
    printf 'LINE:%s\n' "$line" >> '{}'
    printf '{{"event":"output","command":0,"stream":"stdout","text":"ok\\n"}}\n'
    printf '{{"event":"exited","command":0,"exit":{{"code":0}}}}\n'
    printf '{{"event":"finished","applied":false,"kept":"cccccccccccccccccccccccccccccccc","policy_line":null,"changeset":{{"added":[],"changed":[],"deleted":[]}},"receipt":{{"ignored":{{"added":0,"changed":0,"deleted":0}}}},"signature":{{"alg":"hybrid"}}}}\n'
    ;;
  "kept delete")
    printf '{{"deleted":"cccccccccccccccccccccccccccccccc"}}\n'
    ;;
  *)
    printf '{{"error":{{"code":"usage","message":"unexpected args"}}}}\n'
    exit 2
    ;;
esac
"#,
            log_file.display(),
            log_file.display()
        ),
    )
    .unwrap();
    let mut perms = fs::metadata(&fake_sandbox).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fake_sandbox, perms).unwrap();

    // 1. Hook claims `cargo test --manifest-path repos/child/Cargo.toml` from parent.
    let payload = json!({
        "tool_name": "Bash",
        "cwd": parent.to_str().unwrap(),
        "tool_input": {
            "command": "cargo test --manifest-path repos/child/Cargo.toml --offline"
        }
    });
    let mut hook_cmd = Command::new(bin())
        .args(["hook", "--default-config", default_cfg.to_str().unwrap()])
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    hook_cmd
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = hook_cmd.wait_with_output().unwrap();
    assert!(out.status.success());
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rewritten = answer["hookSpecificOutput"]["updatedInput"]["command"]
        .as_str()
        .unwrap();
    assert!(
        rewritten.contains("cargo test --manifest-path repos/child/Cargo.toml --offline"),
        "expected unrewritten manifest path in hook wrapper `{rewritten}`"
    );

    // 2. Direct `poet-sandbox-hook run` mounts the nested repo as `/work` and rewrites manifest path.
    let run_out = Command::new(bin())
        .args([
            "run",
            "--dir",
            parent.to_str().unwrap(),
            "--no-seed",
            "--no-condense",
            "--json",
            "--",
            "cargo test --manifest-path repos/child/Cargo.toml --offline",
        ])
        .env("HOME", tmp.path())
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let logged = fs::read_to_string(&log_file).unwrap();
    assert!(
        logged.contains(&format!("--workspace {}", canon_child.display())),
        "expected nested repo workspace in log:\n{logged}"
    );
    assert!(
        logged.contains(
            r#""argv":["sh","-c","cargo test --manifest-path /work/Cargo.toml --offline"]"#
        ),
        "expected guest-rewritten manifest path in log:\n{logged}"
    );
}

#[test]
fn hook_honors_poet_sandbox_hook_config_and_run_passes_detect_dir_and_toolchain() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let sub = repo.join("measurements/triage");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("Cargo.toml"), "[package]\nname = \"triage\"\n").unwrap();
    init_git_repo(&repo);
    let canon_sub = fs::canonicalize(&sub).unwrap();
    let cfg_file = tmp.path().join("custom-hook.toml");
    fs::write(&cfg_file, "commands = [\"cargo test\"]\n").unwrap();

    let log_file = tmp.path().join("detect.log");
    let fake_sandbox = tmp.path().join("fake-poet-sandbox-detect");
    fs::write(
        &fake_sandbox,
        format!(
            r#"#!/bin/sh
set -eu
if [ "$1" = "--json" ]; then shift; fi
case "$1 $2" in
  "policy path")
    printf '{{"path":"/fake/policy.toml","exists":false}}\n'
    ;;
  "seed list")
    printf '{{"seeds":[]}}\n'
    ;;
  "vm session")
    printf 'ARGS:%s\n' "$*" >> '{}'
    read -r _line
    printf '{{"event":"output","command":0,"stream":"stdout","text":"ok\\n"}}\n'
    printf '{{"event":"exited","command":0,"exit":{{"code":0}}}}\n'
    printf '{{"event":"finished","applied":false,"kept":"dddddddddddddddddddddddddddddddd","policy_line":null,"changeset":{{"added":[],"changed":[],"deleted":[]}},"receipt":{{"ignored":{{"added":0,"changed":0,"deleted":0}}}},"signature":{{"alg":"hybrid"}}}}\n'
    ;;
  "kept delete")
    printf '{{"deleted":"dddddddddddddddddddddddddddddddd"}}\n'
    ;;
  *)
    printf '{{"error":{{"code":"usage","message":"unexpected args"}}}}\n'
    exit 2
    ;;
esac
"#,
            log_file.display()
        ),
    )
    .unwrap();
    let mut perms = fs::metadata(&fake_sandbox).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fake_sandbox, perms).unwrap();

    // 1. `POET_SANDBOX_HOOK_CONFIG` is honored by `poet-sandbox-hook hook`.
    let payload = json!({
        "tool_name": "Bash",
        "cwd": repo.canonicalize().unwrap().display().to_string(),
        "tool_input": {"command": "cargo test --manifest-path measurements/triage/Cargo.toml"}
    });
    let mut hook_cmd = Command::new(bin())
        .arg("hook")
        .env("POET_SANDBOX_HOOK_CONFIG", &cfg_file)
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    hook_cmd
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = hook_cmd.wait_with_output().unwrap();
    assert!(out.status.success());
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(answer["hookSpecificOutput"]["updatedInput"]["command"]
        .as_str()
        .unwrap()
        .contains("measurements/triage/Cargo.toml"));

    // 2. `poet-sandbox-hook run` passes `--detect-dir <sub_dir>` and `--toolchain rust`.
    let run_out = Command::new(bin())
        .args([
            "run",
            "--dir",
            repo.to_str().unwrap(),
            "--no-condense",
            "--json",
            "--",
            "cargo test --manifest-path measurements/triage/Cargo.toml",
        ])
        .env("HOME", tmp.path())
        .env("POET_SANDBOX_HOOK_BIN", &fake_sandbox)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let logged = fs::read_to_string(&log_file).unwrap();
    assert!(
        logged.contains(&format!("--detect-dir {}", canon_sub.display())),
        "expected --detect-dir in log:\n{logged}"
    );
    assert!(
        logged.contains("--toolchain rust"),
        "expected --toolchain rust in log:\n{logged}"
    );
}

#[test]
fn json_errors_go_to_stderr_and_usage_or_config_errors_exit_2() {
    let tmp = tempfile::tempdir().unwrap();
    let schema = load_schema();

    // 1. `run --json` usage error -> stderr JSON, stdout empty, exit 2.
    let run_usage = Command::new(bin())
        .args(["run", "--json", "--unknown-flag"])
        .output()
        .unwrap();
    assert_eq!(run_usage.status.code(), Some(2));
    assert!(
        run_usage.stdout.is_empty(),
        "stdout must be empty: {}",
        String::from_utf8_lossy(&run_usage.stdout)
    );
    let err_doc: Value = serde_json::from_slice(&run_usage.stderr).unwrap();
    jsonschema::validate(&schema["outputs"]["error"], &err_doc).unwrap();
    assert_eq!(err_doc["error"]["code"], "usage");

    // 2. `run --json` domain error (outside git repo) -> stderr JSON, stdout empty, exit 125.
    let plain_dir = tmp.path().join("not-a-repo");
    fs::create_dir_all(&plain_dir).unwrap();
    let run_no_repo = Command::new(bin())
        .args([
            "run",
            "--dir",
            plain_dir.to_str().unwrap(),
            "--json",
            "--",
            "true",
        ])
        .env("HOME", tmp.path())
        .output()
        .unwrap();
    assert_eq!(run_no_repo.status.code(), Some(125));
    assert!(
        run_no_repo.stdout.is_empty(),
        "stdout must be empty: {}",
        String::from_utf8_lossy(&run_no_repo.stdout)
    );
    let err_doc: Value = serde_json::from_slice(&run_no_repo.stderr).unwrap();
    jsonschema::validate(&schema["outputs"]["error"], &err_doc).unwrap();
    assert_eq!(err_doc["error"]["code"], "not_a_repository");

    // 3. `hook` with invalid config -> exit 2, stderr non-empty, stdout empty.
    let bad_cfg = tmp.path().join("bad.toml");
    fs::write(&bad_cfg, "unknown_key = true\n").unwrap();
    let mut hook_cmd = Command::new(bin())
        .args(["hook", "--config", bad_cfg.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    hook_cmd
        .stdin
        .take()
        .unwrap()
        .write_all(
            json!({
                "tool_name": "Bash",
                "cwd": tmp.path().to_str().unwrap(),
                "tool_input": {"command": "cargo test"}
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
    let hook_out = hook_cmd.wait_with_output().unwrap();
    assert_eq!(hook_out.status.code(), Some(2));
    assert!(hook_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&hook_out.stderr).contains("unknown key"));

    // 4. `install --json` with invalid settings JSON -> stderr JSON, stdout empty, exit 2.
    let bad_settings = tmp.path().join("settings.json");
    fs::write(&bad_settings, "{not valid json").unwrap();
    let install_bad = Command::new(bin())
        .args([
            "install",
            "--project",
            tmp.path().to_str().unwrap(),
            "--settings",
            bad_settings.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(install_bad.status.code(), Some(2));
    assert!(install_bad.stdout.is_empty());
    let err_doc: Value = serde_json::from_slice(&install_bad.stderr).unwrap();
    jsonschema::validate(&schema["outputs"]["error"], &err_doc).unwrap();
    assert_eq!(err_doc["error"]["code"], "config_invalid");

    // 5. `install --json` with unknown arg -> stderr JSON, stdout empty, exit 2.
    let install_usage = Command::new(bin())
        .args(["install", "--json", "--bogus"])
        .output()
        .unwrap();
    assert_eq!(install_usage.status.code(), Some(2));
    assert!(install_usage.stdout.is_empty());
    let err_doc: Value = serde_json::from_slice(&install_usage.stderr).unwrap();
    jsonschema::validate(&schema["outputs"]["error"], &err_doc).unwrap();
    assert_eq!(err_doc["error"]["code"], "usage");
}

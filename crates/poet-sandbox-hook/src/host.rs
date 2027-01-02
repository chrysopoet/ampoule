//! The real system adapter of [`Host`]: `git`, `poet-sandbox`, optional `poet-filter` and the filesystem.
//!
//! Reads `poet-sandbox --json` output and translates it into domain events without embedding policy or
//! seed rules.

use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::{
    default_data_dir, filter_patch, find_program, run, Counts, Error, Exit, Finished, Host,
    PolicyState, RunReport, RunRequest, Seed, SeedRequest, SessionEvent, SessionRequest, Stream,
};

/// The real host system adapter.
#[derive(Debug, Clone)]
pub struct System {
    /// Path to the `poet-sandbox` executable.
    pub sandbox: PathBuf,
    /// Path to the optional `poet-filter` executable, or `None` to leave output unmodified.
    pub filter: Option<PathBuf>,
}

/// Options for running a command from a CLI entrypoint (`poet-sandbox exec` or
/// `poet-sandbox-hook run`).
#[derive(Debug, Clone)]
pub struct CliRun {
    /// Working directory inside a Git repository (defaults to current working directory).
    pub dir: Option<PathBuf>,
    /// Shell command line to execute via `sh -c`.
    pub command: String,
    /// Optional override for patches/receipts storage directory.
    pub data_dir: Option<PathBuf>,
    /// Additional outbound hosts allowed for this run.
    pub allow_hosts: Vec<String>,
    /// Whether automatic read-only build seeds are enabled.
    pub use_seeds: bool,
    /// Disable optional `poet-filter` output condensation.
    pub no_condense: bool,
    /// Require an existing workspace policy instead of zero-config offline mode.
    pub require_policy: bool,
    /// Whether stdout is reserved for a JSON report (streams child output to stderr).
    pub as_json: bool,
}

/// Canonicalizes `opts.dir`, resolves the data directory, and runs `opts.command` on `system`,
/// streaming output to stdout/stderr (or stderr-only when `opts.as_json` is true).
pub fn run_cli(system: &System, opts: CliRun) -> Result<RunReport, Error> {
    let dir = opts
        .dir
        .map_or_else(std::env::current_dir, Ok)
        .and_then(std::fs::canonicalize)
        .map_err(|e| Error::Usage(format!("the folder cannot be used: {e}")))?;
    let data_dir = match opts.data_dir {
        Some(path) => path,
        None => default_data_dir()?,
    };
    let request = RunRequest {
        dir,
        command: opts.command,
        data_dir,
        condense: !opts.as_json && !opts.no_condense && system.filter.is_some(),
        use_seeds: opts.use_seeds,
        allow_hosts: opts.allow_hosts,
        zero_config: !opts.require_policy,
    };
    run(system, &request, &mut |stream, text| {
        if opts.as_json || stream == Stream::Stderr {
            let _ = write!(io::stderr(), "{text}");
        } else {
            let _ = write!(io::stdout(), "{text}");
            let _ = io::stdout().flush();
        }
    })
}

impl System {
    /// Discovers `poet-sandbox` (from `POET_SANDBOX_HOOK_BIN`, `fallback_sandbox`, or `PATH`) and
    /// optional `poet-filter` (from `POET_SANDBOX_HOOK_FILTER` or `PATH`).
    pub fn discover(fallback_sandbox: Option<PathBuf>) -> Self {
        let sandbox = std::env::var_os("POET_SANDBOX_HOOK_BIN")
            .filter(|v| !v.is_empty() && v != "off")
            .map(PathBuf::from)
            .or(fallback_sandbox)
            .or_else(|| find_program(&[], "poet-sandbox"))
            .unwrap_or_else(|| PathBuf::from("poet-sandbox"));
        let filter = find_program(&["POET_SANDBOX_HOOK_FILTER"], "poet-filter");
        Self { sandbox, filter }
    }
    fn sandbox_cmd(&self) -> Command {
        let mut command = Command::new(&self.sandbox);
        command.arg("--json");
        command
    }

    fn sandbox_json(&self, args: &[&str]) -> Result<Value, Error> {
        let out = self
            .sandbox_cmd()
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| {
                Error::PoetSandboxUnavailable(format!("{}: {e}", self.sandbox.display()))
            })?;
        if let Ok(value) = serde_json::from_slice::<Value>(&out.stdout) {
            if let Some(error) = value.get("error") {
                return Err(sandbox_error(error));
            }
            if !out.status.success() {
                return Err(Error::SandboxFailed {
                    code: None,
                    detail: format!("poet-sandbox {} ended with {}", args.join(" "), out.status),
                });
            }
            return Ok(value);
        }
        if let Some(err) = parse_stderr_error(&out.stderr) {
            return Err(err);
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = if !stderr.trim().is_empty() {
            format!("poet-sandbox {} failed: {}", args.join(" "), stderr.trim())
        } else if !out.status.success() {
            format!("poet-sandbox {} ended with {}", args.join(" "), out.status)
        } else {
            format!("poet-sandbox {} printed no JSON", args.join(" "))
        };
        Err(Error::SandboxFailed { code: None, detail })
    }
}

fn parse_stderr_error(stderr: &[u8]) -> Option<Error> {
    let text = std::str::from_utf8(stderr).ok()?;
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            if let Some(error) = value.get("error") {
                return Some(sandbox_error(error));
            }
        }
    }
    None
}

fn sandbox_error(error: &Value) -> Error {
    Error::SandboxFailed {
        code: error
            .get("code")
            .and_then(Value::as_str)
            .map(str::to_string),
        detail: error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no message")
            .to_string(),
    }
}

impl Host for System {
    fn git_root(&self, dir: &Path) -> Option<PathBuf> {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "--show-toplevel"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        (out.status.success() && !text.trim().is_empty()).then(|| {
            let raw = PathBuf::from(text.trim());
            std::fs::canonicalize(&raw).unwrap_or(raw)
        })
    }

    fn canonical_dir(&self, dir: &Path) -> Option<PathBuf> {
        let path = std::fs::canonicalize(dir).ok()?;
        path.is_dir().then_some(path)
    }

    fn policy(&self, root: &Path) -> Result<PolicyState, Error> {
        let root = root.to_string_lossy();
        match self.sandbox_json(&["policy", "path", "--workspace", &root]) {
            Ok(value) => parse_policy_path(&value),
            Err(Error::SandboxFailed { code: Some(c), .. }) if c == "no_workspace" => {
                Ok(PolicyState::NoWorkspace)
            }
            Err(e) => Err(e),
        }
    }

    fn session(
        &self,
        request: &SessionRequest,
        event: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), Error> {
        let mut cmd = self.sandbox_cmd();
        cmd.args(["vm", "session", "--keep"]);
        if request.init {
            cmd.arg("--init");
            if request.policy.is_none() {
                cmd.arg("--auto-detect");
                for dir in &request.detect_dirs {
                    cmd.arg("--detect-dir").arg(dir);
                }
                for tool in &request.toolchains {
                    cmd.args(["--toolchain", tool]);
                }
            }
        }
        cmd.arg("--workspace").arg(&request.root);
        if let Some(policy) = &request.policy {
            cmd.arg("--policy").arg(policy);
        }
        for host in &request.allow_hosts {
            cmd.args(["--allow-host", host]);
        }
        for seed in &request.seeds {
            cmd.args(["--seed", &format!("{}={}", seed.path, seed.digest)]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                Error::PoetSandboxUnavailable(format!("{}: {e}", self.sandbox.display()))
            })?;
        let mut line = json!({"argv": request.argv});
        if let Some(dir) = &request.dir {
            line["dir"] = Value::String(dir.clone());
        }
        {
            let mut stdin = child.stdin.take().expect("stdin is piped");
            writeln!(stdin, "{line}").map_err(|e| Error::SandboxFailed {
                code: None,
                detail: format!("the command could not be given to poet-sandbox: {e}"),
            })?;
        }
        let stderr = child.stderr.take().expect("stderr is piped");
        let stderr_reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = std::io::Read::read_to_end(&mut BufReader::new(stderr), &mut bytes);
            bytes
        });
        let stdout = child.stdout.take().expect("stdout is piped");
        let mut failure = None;
        for line in BufReader::new(stdout).lines() {
            let line = line.map_err(|e| Error::SandboxFailed {
                code: None,
                detail: format!("poet-sandbox's output could not be read: {e}"),
            })?;
            match parse_event(&line) {
                Ok(Some(e)) => event(e),
                Ok(None) => {}
                Err(e) => failure = Some(e),
            }
        }
        let status = child.wait().map_err(|e| Error::SandboxFailed {
            code: None,
            detail: format!("poet-sandbox could not be waited for: {e}"),
        })?;
        let stderr_bytes = stderr_reader.join().unwrap_or_default();
        match failure {
            Some(e) => Err(e),
            None if !status.success() => {
                if let Some(e) = parse_stderr_error(&stderr_bytes) {
                    return Err(e);
                }
                let stderr_text = String::from_utf8_lossy(&stderr_bytes);
                let detail = if stderr_text.trim().is_empty() {
                    format!("poet-sandbox vm session ended with {status}")
                } else {
                    format!("poet-sandbox vm session failed: {}", stderr_text.trim())
                };
                Err(Error::SandboxFailed { code: None, detail })
            }
            None => Ok(()),
        }
    }

    fn patch(
        &self,
        kept: &str,
        out: &Path,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Error> {
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        let mut child = Command::new(&self.sandbox)
            .args(["kept", "patch", kept])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                Error::PoetSandboxUnavailable(format!("{}: {e}", self.sandbox.display()))
            })?;
        let file = std::fs::File::create(out).map_err(|e| io(out, e))?;
        let mut writer = std::io::BufWriter::new(file);
        let mut reader = BufReader::new(child.stdout.take().expect("stdout is piped"));
        let missing = filter_patch(&mut reader, &mut writer, paths)
            .and_then(|missing| writer.flush().map(|()| missing))
            .map_err(|e| io(out, e))?;
        let status = child.wait().map_err(|e| Error::SandboxFailed {
            code: None,
            detail: format!("poet-sandbox could not be waited for: {e}"),
        })?;
        if !status.success() {
            return Err(Error::SandboxFailed {
                code: None,
                detail: format!("poet-sandbox kept patch {kept} ended with {status}"),
            });
        }
        Ok(missing)
    }

    fn delete_kept(&self, kept: &str) -> Result<(), Error> {
        self.sandbox_json(&["kept", "delete", kept, "--yes"])
            .map(drop)
    }

    fn condense(&self, command: &str, output: &str, full: &Path) -> Option<String> {
        let filter = self.filter.as_ref()?;
        let mut child = Command::new(filter)
            .args(["filter", "--command", command, "--full-output"])
            .arg(full)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let text = output.to_string();
        let writer = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
        let out = child.wait_with_output().ok()?;
        let _ = writer.join();
        (out.status.success()).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        std::fs::write(path, bytes).map_err(|e| io(path, e))
    }

    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, Error> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(path, e)),
        }
    }

    fn repository_files(&self, root: &Path) -> Result<Vec<String>, Error> {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| io(root, e))?;
        if !out.status.success() {
            return Err(Error::Io {
                path: root.display().to_string(),
                detail: format!("git ls-files ended with {}", out.status),
            });
        }
        Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .filter_map(|p| String::from_utf8(p.to_vec()).ok())
            .collect())
    }

    fn seeds(&self, root: &Path) -> Result<Vec<Seed>, Error> {
        let root = root.to_string_lossy();
        match self.sandbox_json(&["seed", "list", "--workspace", &root]) {
            Ok(value) => parse_seeds(&value),
            Err(Error::SandboxFailed { code: Some(c), .. }) if c == "no_workspace" => {
                Ok(Vec::new())
            }
            Err(e) => Err(e),
        }
    }

    fn make_seed(&self, request: &SeedRequest) -> Result<Seed, Error> {
        let mut args = vec![
            "seed",
            "make",
            "--kept",
            &request.kept,
            "--path",
            &request.path,
            "--label",
            &request.label,
        ];
        for part in &request.only {
            args.extend(["--only", part]);
        }
        parse_seed(&self.sandbox_json(&args)?).ok_or_else(|| Error::SandboxFailed {
            code: None,
            detail: "poet-sandbox seed make printed an unknown shape".into(),
        })
    }

    fn delete_seed(&self, root: &Path, digest: &str) -> Result<(), Error> {
        let root = root.to_string_lossy();
        self.sandbox_json(&["seed", "delete", digest, "--workspace", &root, "--yes"])
            .map(drop)
    }
}

fn parse_seed(value: &Value) -> Option<Seed> {
    Some(Seed {
        digest: value.get("digest")?.as_str()?.to_string(),
        label: value.get("label")?.as_str()?.to_string(),
    })
}

/// Parses `poet-sandbox seed list --json`.
pub fn parse_seeds(value: &Value) -> Result<Vec<Seed>, Error> {
    let bad = || Error::SandboxFailed {
        code: None,
        detail: format!("poet-sandbox seed list printed an unknown shape: {value}"),
    };
    value
        .get("seeds")
        .and_then(Value::as_array)
        .ok_or_else(bad)?
        .iter()
        .map(|s| parse_seed(s).ok_or_else(bad))
        .collect()
}

fn io(path: &Path, e: std::io::Error) -> Error {
    Error::Io {
        path: path.display().to_string(),
        detail: e.to_string(),
    }
}

/// Parses `poet-sandbox policy path --json`.
pub fn parse_policy_path(value: &Value) -> Result<PolicyState, Error> {
    let bad = || Error::SandboxFailed {
        code: None,
        detail: format!("poet-sandbox policy path printed an unknown shape: {value}"),
    };
    let path = PathBuf::from(value.get("path").and_then(Value::as_str).ok_or_else(bad)?);
    match value
        .get("exists")
        .and_then(Value::as_bool)
        .ok_or_else(bad)?
    {
        true => Ok(PolicyState::Present(path)),
        false => Ok(PolicyState::Absent(path)),
    }
}

/// Parses one JSONL event from `poet-sandbox vm session`.
pub fn parse_event(line: &str) -> Result<Option<SessionEvent>, Error> {
    let bad = |what: &str| Error::SandboxFailed {
        code: None,
        detail: format!("poet-sandbox printed {what}: {line}"),
    };
    let value: Value = serde_json::from_str(line).map_err(|_| bad("a line that is not JSON"))?;
    if let Some(error) = value.get("error").filter(|_| value.get("event").is_none()) {
        return Err(sandbox_error(error));
    }
    match value.get("event").and_then(Value::as_str) {
        Some("output") => {
            let stream = match value.get("stream").and_then(Value::as_str) {
                Some("stdout") => Stream::Stdout,
                Some("stderr") => Stream::Stderr,
                _ => return Err(bad("an output event with no stream")),
            };
            let text = value
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("an output event with no text"))?;
            Ok(Some(SessionEvent::Output(stream, text.to_string())))
        }
        Some("exited") => Ok(Some(SessionEvent::Exited(
            parse_exit(value.get("exit")).ok_or_else(|| bad("an unknown exit"))?,
        ))),
        Some("refused") => Err(match value.get("error") {
            Some(error) => sandbox_error(error),
            None => bad("a refused command"),
        }),
        Some("finished") => {
            let receipt = value
                .get("receipt")
                .ok_or_else(|| bad("a finished event with no receipt"))?;
            let changes = value
                .get("changeset")
                .ok_or_else(|| bad("a finished event with no changeset"))?;
            let length = |key: &str| {
                changes
                    .get(key)
                    .and_then(Value::as_array)
                    .map_or(0, |a| a.len() as u64)
            };
            let mut paths = BTreeSet::new();
            for key in ["added", "changed", "deleted"] {
                for change in changes
                    .get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let path = change
                        .get("path")
                        .and_then(Value::as_str)
                        .ok_or_else(|| bad("a change with no path"))?;
                    if change.get("kind").and_then(Value::as_str) != Some("directory") {
                        paths.insert(path.to_string());
                    }
                }
            }
            let ignored = receipt.get("ignored");
            let count = |key: &str| {
                ignored
                    .and_then(|i| i.get(key))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            };
            Ok(Some(SessionEvent::Finished(Finished {
                kept: value
                    .get("kept")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                changes: Counts {
                    added: length("added"),
                    changed: length("changed"),
                    deleted: length("deleted"),
                },
                paths,
                ignored: Counts {
                    added: count("added"),
                    changed: count("changed"),
                    deleted: count("deleted"),
                },
                policy_line: value
                    .get("policy_line")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                receipt: json!({"receipt": receipt, "signature": value.get("signature")})
                    .to_string(),
            })))
        }
        _ => Ok(None),
    }
}

fn parse_exit(exit: Option<&Value>) -> Option<Exit> {
    let exit = exit?;
    if let Some(code) = exit.get("code").and_then(Value::as_i64) {
        return Some(Exit::Code(code as i32));
    }
    if let Some(signal) = exit.get("signal").and_then(Value::as_i64) {
        return Some(Exit::Signal(signal as i32));
    }
    if exit.get("timed_out").is_some() || exit.get("interrupted").is_some() {
        return Some(Exit::TimedOut);
    }
    exit.get("not_started")
        .map(|r| Exit::NotStarted(r.as_str().map_or_else(|| r.to_string(), str::to_string)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_output_and_exit_events() {
        assert_eq!(
            parse_event(r#"{"event":"output","command":0,"stream":"stderr","text":"hi\n"}"#)
                .unwrap(),
            Some(SessionEvent::Output(Stream::Stderr, "hi\n".into()))
        );
        assert_eq!(
            parse_event(r#"{"event":"exited","command":0,"exit":{"code":3}}"#).unwrap(),
            Some(SessionEvent::Exited(Exit::Code(3)))
        );
        assert_eq!(
            parse_event(r#"{"event":"exited","command":0,"exit":{"timed_out":true}}"#).unwrap(),
            Some(SessionEvent::Exited(Exit::TimedOut))
        );
        assert_eq!(
            parse_event(
                r#"{"event":"exited","command":0,"exit":{"not_started":"no such program"}}"#
            )
            .unwrap(),
            Some(SessionEvent::Exited(Exit::NotStarted(
                "no such program".into()
            )))
        );
    }

    #[test]
    fn reads_the_finished_event() {
        let line = r#"{"event":"finished","applied":false,"kept":"0123456789abcdef0123456789abcdef","policy_line":"hosts = [\"a.io\"]","changeset":{"added":[{"path":"a"}],"changed":[],"deleted":[{"path":"b"},{"path":"c"}]},"receipt":{"ignored":{"added":5,"changed":0,"deleted":1}},"signature":{"algorithm":"ed25519+ml-dsa-65"}}"#;
        let Some(SessionEvent::Finished(f)) = parse_event(line).unwrap() else {
            panic!("not finished")
        };
        assert_eq!(f.kept.as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert_eq!(
            f.changes,
            Counts {
                added: 1,
                changed: 0,
                deleted: 2
            }
        );
        assert_eq!(
            f.ignored,
            Counts {
                added: 5,
                changed: 0,
                deleted: 1
            }
        );
        assert_eq!(f.policy_line.as_deref(), Some("hosts = [\"a.io\"]"));
        assert!(f.receipt.contains("signature"));
    }

    #[test]
    fn an_error_line_and_a_refused_command_are_sandbox_failures() {
        let e = parse_event(r#"{"error":{"code":"runner_refused","message":"stale runner"}}"#)
            .unwrap_err();
        assert_eq!(e.code(), "sandbox_failed");
        assert_eq!(
            e,
            Error::SandboxFailed {
                code: Some("runner_refused".into()),
                detail: "stale runner".into()
            }
        );
        let e = parse_event(
            r#"{"event":"refused","line":1,"error":{"code":"usage","message":"bad dir"}}"#,
        )
        .unwrap_err();
        assert_eq!(e.code(), "sandbox_failed");
        assert_eq!(
            parse_event("not json").unwrap_err().code(),
            "sandbox_failed"
        );
    }

    #[test]
    fn reads_the_policy_path() {
        assert_eq!(
            parse_policy_path(&json!({"exists": true, "path": "/p.toml"})).unwrap(),
            PolicyState::Present("/p.toml".into())
        );
        assert_eq!(
            parse_policy_path(&json!({"exists": false, "path": "/p.toml"})).unwrap(),
            PolicyState::Absent("/p.toml".into())
        );
        assert!(parse_policy_path(&json!({"path": "/p.toml"})).is_err());
    }

    #[test]
    fn decodes_sandbox_json_errors_from_stderr() {
        let stderr = br#"poet-sandbox: note
{"error":{"code":"no_workspace","message":"not inside a workspace"}}
"#;
        assert_eq!(
            parse_stderr_error(stderr),
            Some(Error::SandboxFailed {
                code: Some("no_workspace".into()),
                detail: "not inside a workspace".into(),
            })
        );
        assert_eq!(parse_stderr_error(b"plain text error\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn system_policy_and_seeds_treat_stderr_no_workspace_as_absent() {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("poet-sandbox-hook-stderr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake-poet-sandbox");
        std::fs::write(
            &fake,
            "#!/bin/sh\nprintf '{\"error\":{\"code\":\"no_workspace\",\"message\":\"no ws\"}}\\n' >&2\nexit 2\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        let sys = System {
            sandbox: fake,
            filter: None,
        };
        assert_eq!(sys.policy(&dir).unwrap(), PolicyState::NoWorkspace);
        assert_eq!(sys.seeds(&dir).unwrap(), Vec::new());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
